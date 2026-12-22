//! What the Stats sections are drawn with: tiles, heatmaps, columns and
//! rows, each value with its details in a tooltip.

use crate::localtime;
use crate::ui::brands::Brand;
use crate::ui::design::*;
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::widgets;

use super::{Ctx, DAYS};

/// Largest ring, in physical pixels.
pub const RING_MAX: u16 = 512;
/// Shares a ring can show, so a changing number does not fill the atlas.
pub const RING_STEPS: u32 = 200;

/// The coverage of a ring of `size` px, `share` of the way round from the
/// top, clockwise.
pub fn ring_mask(size: u16, share: f32) -> Vec<u8> {
    let n = usize::from(size);
    let outer = f32::from(size) * 0.5;
    let inner = outer * 0.76;
    let (end_x, end_y) = {
        let angle = share * std::f32::consts::TAU;
        (angle.sin(), -angle.cos())
    };
    let cover = |distance: f32| (distance + 0.5).clamp(0.0, 1.0);
    let mut mask = vec![0u8; n * n];
    for (i, out) in mask.iter_mut().enumerate() {
        let x = (i % n) as f32 + 0.5 - outer;
        let y = (i / n) as f32 + 0.5 - outer;
        let r = x.hypot(y);
        let mut a = cover(outer - 0.5 - r) * cover(r - inner);
        if a > 0.0 && share < 1.0 {
            // How far the pixel is past the start and before the end.
            let (start, end) = (cover(x), cover(end_y * x - end_x * y));
            a *= if share <= 0.5 {
                start.min(end)
            } else {
                start.max(end)
            };
        }
        *out = (a * 255.0).round() as u8;
    }
    mask
}

/// Places modules of `spans` twelfths and their heights in rows, in a
/// width of `w`; one per row unless `wide`. The modules of a row are as tall
/// as its tallest one. Returns the places and the height used.
pub(super) fn grid(w: f32, gap: f32, wide: bool, items: &[(u8, f32)]) -> (Vec<Rect>, f32) {
    let column = (w + gap) / 12.0;
    let mut out: Vec<Rect> = Vec::with_capacity(items.len());
    let (mut y, mut at, mut row) = (0.0, 0u8, 0);
    for &(span, height) in items {
        let span = if wide { span.clamp(1, 12) } else { 12 };
        if at + span > 12 {
            y = close_row(&mut out[row..], y, gap);
            (at, row) = (0, out.len());
        }
        let x = (f32::from(at) * column).round();
        let right = (f32::from(at + span) * column - gap).round();
        out.push(Rect::new(x, y, (right - x).max(0.0), height));
        at += span;
    }
    if !out.is_empty() {
        y = close_row(&mut out[row..], y, gap) - gap;
    }
    (out, y)
}

/// Makes a row's modules equally tall; returns where the next one starts.
fn close_row(row: &mut [Rect], y: f32, gap: f32) -> f32 {
    let height = row.iter().map(|r| r.h).fold(0.0, f32::max).ceil();
    for module in row {
        module.h = height;
    }
    y + height + gap
}

type Draw<'m> = Box<dyn FnOnce(&mut Ctx, Rect) + 'm>;

/// A module of the mosaic.
pub(super) struct Module<'m> {
    title: &'static str,
    /// Next to the title, muted.
    note: String,
    /// The tooltip of the whole module.
    detail: String,
    /// Height of its content.
    height: f32,
    draw: Draw<'m>,
}

impl<'m> Module<'m> {
    pub(super) fn new(
        title: &'static str,
        height: f32,
        draw: impl FnOnce(&mut Ctx, Rect) + 'm,
    ) -> Self {
        Self {
            title,
            note: String::new(),
            detail: String::new(),
            height,
            draw: Box::new(draw),
        }
    }

    pub(super) fn note(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }

    pub(super) fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    /// A module with a number and a line under it.
    pub(super) fn figure(
        ctx: &Ctx,
        title: &'static str,
        value: String,
        note: String,
        detail: impl Into<String>,
    ) -> Self {
        Self::new(title, figure_height(ctx, false), move |ctx, area| {
            figure(ctx, area, &value, &note, false);
        })
        .detail(detail)
    }
}

/// The width a full-width module leaves for its content.
pub(super) fn content_width(ctx: &Ctx, w: f32) -> f32 {
    (w - ctx.p.s(SPACE[4]) * 2.0).max(0.0)
}

/// Draws `modules` as cards of `spans` twelfths; returns the `y` below them.
pub(super) fn mosaic(
    ctx: &mut Ctx,
    spans: &[u8],
    modules: Vec<Module>,
    x0: f32,
    y: f32,
    w: f32,
) -> f32 {
    let t = *ctx.p.tokens();
    let pad = ctx.p.s(SPACE[4]);
    let gap = ctx.p.s(SPACE[4]);
    let header = ctx.p.s(LABEL_STRONG.line() + SPACE[3]);
    let wide = w >= ctx.p.s(STATS_GRID_MIN_W);
    let items: Vec<(u8, f32)> = spans
        .iter()
        .zip(&modules)
        .map(|(&span, m)| (span, m.height + header + pad * 2.0))
        .collect();
    let (places, height) = grid(w, gap, wide, &items);
    let radius = ctx.p.s(radius_md());
    let muted = ctx.muted();
    for (place, module) in places.into_iter().zip(modules) {
        let card = Rect::new(x0 + place.x, y + place.y, place.w, place.h);
        let hovered = !module.detail.is_empty() && ctx.detail(card, module.detail);
        let border = if hovered { t.accent } else { t.border };
        ctx.p.rect(
            card,
            rgba(t.surface_elevated, 1.0),
            Some(rgba(border, 1.0)),
            radius,
            ctx.clip,
        );
        // Out of the page: its tooltip region is clipped away too.
        if card.intersect(ctx.clip).is_empty() {
            continue;
        }
        let inner = Rect::new(
            card.x + pad,
            card.y + pad,
            (card.w - pad * 2.0).max(8.0),
            (card.h - pad * 2.0).max(0.0),
        );
        let title = ctx.p.styled(module.title, LABEL_STRONG, Some(inner.w));
        let line = ctx.p.s(LABEL_STRONG.line());
        let fg = ctx.p.fg(1.0);
        ctx.p
            .emit_centered_y(&title, inner.x, inner.y, line, fg, ctx.clip);
        let note_x = inner.x + title.width + ctx.p.s(SPACE[3]);
        let room = inner.right() - note_x;
        if !module.note.is_empty() && room > ctx.p.s(SPACE[6]) {
            let note = ctx.p.styled(&module.note, CAPTION, Some(room));
            ctx.p
                .emit_centered_y(&note, note_x, inner.y, line, muted, ctx.clip);
        }
        let area = Rect::new(inner.x, inner.y + header, inner.w, inner.h - header);
        (module.draw)(ctx, area);
    }
    y + height + gap
}

fn figure_style(big: bool) -> TypeStyle {
    let (size, line_height) = if big {
        (STATS_FIGURE_BIG, STATS_FIGURE_BIG_LINE)
    } else {
        (STATS_FIGURE, STATS_FIGURE_LINE)
    };
    TypeStyle {
        size,
        line_height,
        ..TITLE
    }
}

pub(super) fn figure_height(ctx: &Ctx, big: bool) -> f32 {
    ctx.p
        .s(figure_style(big).line() + SPACE[1] + CAPTION.line())
}

/// A number and the muted line under it.
pub(super) fn figure(ctx: &mut Ctx, area: Rect, value: &str, note: &str, big: bool) {
    let style = figure_style(big);
    let mut shaped = ctx.p.styled(value, style, None);
    if shaped.width > area.w {
        // The main number takes the size of the others before it is cut.
        shaped = ctx.p.styled(value, figure_style(false), Some(area.w));
    }
    let line = ctx.p.s(style.line());
    let fg = ctx.p.fg(1.0);
    ctx.p
        .emit_centered_y(&shaped, area.x, area.y, line, fg, ctx.clip);
    if !note.is_empty() {
        let shaped = ctx.p.styled(note, CAPTION, Some(area.w));
        let y = area.y + line + ctx.p.s(SPACE[1]);
        let muted = ctx.muted();
        ctx.p.emit(&shaped, area.x, y, muted, ctx.clip);
    }
}

/// A ring filled to `share` with `label` in its middle, at the left of
/// `area`. Returns what is left at its right.
pub(super) fn ring(ctx: &mut Ctx, area: Rect, share: f32, label: &str, color: [f32; 4]) -> Rect {
    let side = area.h.min(area.w * 0.5).min(f32::from(RING_MAX)).floor();
    let rect = Rect::new(area.x, area.y + ((area.h - side) * 0.5).floor(), side, side);
    let track = rgba(ctx.p.tokens().border, 1.0);
    ctx.p.progress_ring(rect, 1.0, track, ctx.clip);
    ctx.p.progress_ring(rect, share, color, ctx.clip);
    let text = ctx.p.styled(label, LABEL_STRONG, Some(side * 0.74));
    let fg = ctx.p.fg(1.0);
    let x = rect.x + ((side - text.width) * 0.5).floor();
    ctx.p
        .emit_centered_y(&text, x, rect.y, rect.h, fg, ctx.clip);
    let x = rect.right() + ctx.p.s(SPACE[4]);
    Rect::new(x, area.y, (area.right() - x).max(0.0), area.h)
}

/// A horizontal bar filled to `share`.
pub(super) fn meter(ctx: &mut Ctx, bar: Rect, share: f32, color: [f32; 4]) {
    let track = rgba(ctx.p.tokens().border, 1.0);
    let radius = bar.h * 0.5;
    ctx.p.rect(bar, track, None, radius, ctx.clip);
    if share > 0.0 {
        let w = (bar.w * share.min(1.0)).max(bar.h);
        let fill = Rect::new(bar.x, bar.y, w, bar.h);
        ctx.p.rect(fill, color, None, radius, ctx.clip);
    }
}

/// The bar color: `accent`, or a brand's color.
pub(super) fn bar_fill(ctx: &Ctx, brand: Option<Brand>) -> [f32; 4] {
    rgba(brand.map_or(ctx.p.tokens().accent, Brand::color), 1.0)
}

/// The side of a day and the distance between two, for a heatmap `w` wide.
fn heatmap_cell(ctx: &Ctx, w: f32) -> (f32, f32) {
    let gap = ctx.p.s(SPACE[1] + 1.0).max(2.0);
    let room = ((w - heatmap_labels(ctx) + gap) / 53.0).floor() - gap;
    let cell = room.clamp(ctx.p.s(HEATMAP_CELL), ctx.p.s(HEATMAP_CELL_MAX));
    (cell, cell + gap)
}

/// Room for the names of the weekdays.
fn heatmap_labels(ctx: &Ctx) -> f32 {
    ctx.p.s(SPACE[6] + SPACE[2])
}

/// A year of daily values as weeks × weekdays, in a full-width module; every
/// day shows its date and value on hover. `w` is the module's width.
pub(super) fn heatmap<'m>(
    ctx: &Ctx,
    title: &'static str,
    value: impl Fn(&str) -> u64,
    format: impl Fn(u64) -> String + 'm,
    now_secs: i64,
    offset: i32,
    w: f32,
) -> Module<'m> {
    let w = content_width(ctx, w);
    let today = (now_secs + i64::from(offset)).div_euclid(86_400);
    // Sunday = 0 (1970-01-01 was a Thursday).
    let weekday = (today + 4).rem_euclid(7);
    let (cell, step) = heatmap_cell(ctx, w);
    let label_w = heatmap_labels(ctx);
    let weeks = (((w - label_w + step - cell) / step).floor() as i64).clamp(1, 53);
    let first = today - weekday - (weeks - 1) * 7;
    let values: Vec<u64> = (0..weeks * 7)
        .map(|i| {
            let d = first + i;
            if d > today { 0 } else { value(&day_key(d)) }
        })
        .collect();
    let total: u64 = values.iter().sum();
    let active_days = values.iter().filter(|v| **v > 0).count();
    let note = format!("{} on {active_days} days", format(total));
    let height = ctx.p.s(CAPTION.line() + SPACE[1]) + 7.0 * step + ctx.p.s(SPACE[2]) + cell;
    Module::new(title, height, move |ctx, area| {
        heatmap_days(ctx, area, &values, first, today, &format);
    })
    .note(note)
}

fn day_key(day: i64) -> String {
    localtime::date_string(day * 86_400, 0)
}

/// The days of a [`heatmap`]: `values` from the day `first`.
fn heatmap_days(
    ctx: &mut Ctx,
    area: Rect,
    values: &[u64],
    first: i64,
    today: i64,
    format: &dyn Fn(u64) -> String,
) {
    let t = *ctx.p.tokens();
    let (cell, step) = heatmap_cell(ctx, area.w);
    let gap = step - cell;
    let label_w = heatmap_labels(ctx);
    let weeks = values.len() as i64 / 7;
    let (x0, y, w) = (area.x, area.y, area.w);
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

/// Vertical bars of `values` in `area` (label under every `label_every`-th,
/// none for 0), each with its tooltip.
pub(super) fn columns(
    ctx: &mut Ctx,
    values: &[(String, u64, String)],
    label_every: usize,
    color: [f32; 4],
    area: Rect,
) {
    let t = *ctx.p.tokens();
    let (x0, y, w) = (area.x, area.y, area.w);
    let labels = if label_every > 0 {
        ctx.p.s(SPACE[2] + CAPTION.line())
    } else {
        0.0
    };
    let chart_h = (area.h - labels - ctx.p.hairline()).max(0.0);
    let max = values.iter().map(|(_, v, _)| *v).max().unwrap_or(0).max(1);
    let n = values.len().max(1) as f32;
    let col_w = w / n;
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
}

/// Height of [`columns`] with labels.
pub(super) fn columns_height(ctx: &Ctx) -> f32 {
    ctx.p.s(STATS_CHART_H + SPACE[2] + CAPTION.line())
}

/// What a list row starts with.
pub(super) enum Lead {
    Brand(Brand),
    Icon(Icon),
}

/// A row of a list: a logo or icon, the label (mono or not), a bar of its
/// share and the value at the right; the whole row shows `tip` on hover.
pub(super) struct Row {
    pub(super) lead: Lead,
    pub(super) label: String,
    pub(super) mono: bool,
    pub(super) share: f32,
    pub(super) color: [f32; 4],
    pub(super) value: String,
    pub(super) tip: String,
}

/// A module with a list.
pub(super) fn list(ctx: &Ctx, title: &'static str, rows: Vec<Row>) -> Module<'static> {
    let step = ctx.p.s(metric_row_h() + SPACE[2]) + ctx.p.s(SPACE[1]);
    // An empty list keeps the room of its message.
    let height = (rows.len().max(1) as f32 * step - ctx.p.s(SPACE[1])).max(0.0);
    Module::new(title, height, move |ctx, area| {
        if rows.is_empty() {
            let text = ctx.p.styled("Nothing yet", CAPTION, Some(area.w));
            let muted = ctx.muted();
            ctx.p.emit(&text, area.x, area.y, muted, ctx.clip);
        }
        let mut y = area.y;
        for row in rows {
            bar_row(ctx, row, area.x, y, area.w);
            y += step;
        }
    })
}

fn bar_row(ctx: &mut Ctx, item: Row, x: f32, y: f32, w: f32) {
    let Row {
        lead,
        label,
        mono,
        share,
        color,
        value,
        tip,
    } = item;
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
    let v = ctx.p.styled(&value, CAPTION, Some(w * 0.7));
    let label_w = (row.right() - v.width - ctx.p.s(SPACE[4]) - lx).max(8.0);
    let style = if mono { MONO } else { BODY_MEDIUM };
    let l = ctx.p.styled(&label, style, Some(label_w));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_module_overlaps_or_leaves_the_grid() {
        use super::super::{ai, commands, overview};
        let pages: [&[u8]; 6] = [
            &overview::SPANS,
            &commands::SPANS,
            &ai::SUMMARY,
            &ai::USAGE,
            &ai::MODELS,
            &ai::TASKS,
        ];
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for width in [480.0, 720.0, 1600.0] {
                let (w, gap) = (width * scale, SPACE[4] * scale);
                let wide = width >= STATS_GRID_MIN_W;
                for spans in pages {
                    let items: Vec<(u8, f32)> = spans
                        .iter()
                        .enumerate()
                        .map(|(i, &s)| (s, 90.0 + 13.5 * i as f32))
                        .collect();
                    let (places, height) = grid(w, gap, wide, &items);
                    assert_eq!(places.len(), spans.len());
                    for (i, a) in places.iter().enumerate() {
                        assert!(a.x >= 0.0 && a.right() <= w + 0.5, "{width} {a:?}");
                        assert!(a.y >= 0.0 && a.bottom() <= height + 0.5, "{width} {a:?}");
                        assert!(a.h >= items[i].1 && a.w > 0.0);
                        for b in &places[..i] {
                            let apart =
                                a.x >= b.right() + gap - 1.5 || a.y >= b.bottom() + gap - 0.5;
                            assert!(apart, "{width} {a:?} {b:?}");
                        }
                        // A module alone in its row, or a row without holes.
                        let row: f32 = places
                            .iter()
                            .filter(|b| b.y == a.y)
                            .map(|b| b.w + gap)
                            .sum();
                        assert!((row - gap - w).abs() <= 2.0, "{width}: a hole in {spans:?}");
                    }
                }
            }
        }
        assert_eq!(grid(100.0, 8.0, true, &[]), (Vec::new(), 0.0));
    }

    #[test]
    fn a_ring_covers_its_share() {
        let ink = |share: f32| -> f64 {
            let mask = ring_mask(96, share);
            mask.iter().map(|&a| f64::from(a)).sum()
        };
        let full = ink(1.0);
        for share in [0.1f32, 0.25, 0.5, 0.75, 0.9] {
            let part = ink(share) / full;
            assert!((part - f64::from(share)).abs() < 0.02, "{share}: {part}");
        }
        // From the top, clockwise, and empty in the middle.
        let quarter = ring_mask(96, 0.25);
        let at = |x: usize, y: usize| quarter[y * 96 + x];
        assert_eq!((at(82, 14 + 8), at(14, 22), at(82, 74)), (255, 0, 0));
        assert_eq!(at(48, 48), 0);
    }
}
