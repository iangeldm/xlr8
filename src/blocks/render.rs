//! GPU rendering of command blocks (SPEC 08, redesigned in SPEC 12): block
//! surfaces set apart by space, a one-row header (cwd, branch chip, local
//! time, duration, status badge) over the command, a 2 px `error` accent on
//! failed blocks, the selected block on `accent_soft`, `N lines hidden` when
//! collapsed, floating actions, sticky headers and truncation banners.

use std::collections::VecDeque;
use std::path::Path;
use std::time::Duration;

use winit::window::CursorIcon;

use crate::config::theme::Theme;
use crate::localtime::local_time_string;
use crate::renderer::{ProjectedRow, Renderer};
use crate::shell::record::{CommandRecord, CommandState, RecordOrigin};
use crate::ui::design::{
    ACTION_BUTTON, CAPTION, Elevation, ICON_SM, LABEL, MONO, RADIUS_MD, RADIUS_SM, SPACE,
    StateAlpha, TypeStyle, WEIGHT_MEDIUM,
};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::primitives::UiDrawList;
use crate::ui::state::{HitRegion, WidgetId};
use crate::ui::statusbar::abbreviate_cwd;
use crate::ui::text::{TextCache, UiFont};
use crate::ui::widgets::{self, Painter, Tone};

use super::{BlockId, BlockLayoutEntry, BlockMetrics, BlockViewport};

/// Margin between the blocks and the sides of the viewport, and padding
/// inside a block, in logical pixels.
/// Blocks are not cards (SPEC 12): they span the view and are set apart by
/// space and a hairline; the content is inset from the edge.
const CARD_MARGIN_X: f32 = SPACE[0];
const CARD_PAD_X: f32 = SPACE[5];

/// Inputs needed to render the block viewport for one frame.
pub struct BlocksRenderContext<'a> {
    pub area: Rect,
    pub records: &'a VecDeque<CommandRecord>,
    pub running_elapsed: Option<Duration>,
    pub home: Option<&'a Path>,
    pub metrics: BlockMetrics,
    pub scale: f32,
    pub theme: &'a Theme,
    pub hovered: Option<WidgetId>,
    pub copied_widget: Option<WidgetId>,
    /// Block under the pointer: its actions show.
    pub hovered_block: Option<BlockId>,
    /// Local UTC offset, for the header times.
    pub utc_offset_secs: i32,
    /// `Session restored · <date>` (SPEC 14), for the separator band.
    pub restored_label: Option<&'a str>,
}

/// Formats a command duration compactly (`12ms`, `1.4s`, `2m 05s`).
pub fn format_duration(d: Duration) -> String {
    let ms = d.as_millis();
    if ms < 1_000 {
        format!("{ms}ms")
    } else if d.as_secs() < 60 {
        format!("{:.1}s", d.as_secs_f64())
    } else {
        let total_s = d.as_secs();
        let mins = total_s / 60;
        let secs = total_s % 60;
        format!("{mins}m {secs:02}s")
    }
}

/// Status badge of a command: `✓` (success), `✗ <code>` (any exit other
/// than 0, an interrupt included) or `…` while it runs.
pub fn exit_badge(state: CommandState, exit_code: Option<i32>) -> (Option<Icon>, String, Tone) {
    match state {
        CommandState::Succeeded => (Some(Icon::Check), String::new(), Tone::Success),
        CommandState::Failed => (
            Some(Icon::Close),
            exit_code.unwrap_or(1).to_string(),
            Tone::Error,
        ),
        CommandState::Interrupted => (
            Some(Icon::Close),
            exit_code.unwrap_or(130).to_string(),
            Tone::Error,
        ),
        CommandState::Running => (None, "running".to_owned(), Tone::Neutral),
    }
}

/// Whether a block failed (any exit other than 0).
#[cfg(test)]
fn failed(state: CommandState) -> bool {
    matches!(state, CommandState::Failed | CommandState::Interrupted)
}

/// Whether the actions of `block_id` show: hovered (the pointer over the
/// block or one of its controls) or selected.
pub fn actions_visible(
    block_id: u64,
    selected: Option<BlockId>,
    hovered: Option<WidgetId>,
    pointer_over_block: bool,
) -> bool {
    if selected == Some(BlockId(block_id)) || pointer_over_block {
        return true;
    }
    matches!(
        hovered,
        Some(
            WidgetId::BlockHeader(id)
                | WidgetId::BlockCopyCmd(id)
                | WidgetId::BlockCopyOut(id)
                | WidgetId::BlockRerun(id)
                | WidgetId::BlockToggleCollapse(id)
        ) if id == block_id
    )
}

/// `N lines hidden` (`1 line hidden`).
pub fn hidden_lines_label(n: u64) -> String {
    if n == 1 {
        "1 line hidden".to_owned()
    } else {
        format!("{n} lines hidden")
    }
}

/// Total horizontal inset (one side, physical pixels) reserved by block cards
/// (`CARD_MARGIN_X + CARD_PAD_X`), so `TermSize` fits inside the block width.
pub fn block_pad_x_px(scale: f32) -> f32 {
    (CARD_MARGIN_X * scale).round() + (CARD_PAD_X * scale).round()
}

/// Horizontal X offset where projected terminal output cells begin inside the
/// block viewport (physical pixels). Shared with pointer hit-testing.
pub fn block_output_x(area: Rect, scale: f32) -> f32 {
    area.x + block_pad_x_px(scale)
}

/// Pass 1 of block rendering (lock-free): paints block surfaces, headers and
/// banners into `out`, appends hit regions to `hits`, and returns the visible
/// projected terminal rows to snapshot under a brief `term.lock()`.
pub fn render_blocks_surfaces(
    viewport: &BlockViewport,
    ctx: &BlocksRenderContext<'_>,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
    out: &mut UiDrawList,
    hits: &mut Vec<HitRegion>,
) -> Vec<ProjectedRow> {
    let area = ctx.area;
    if area.is_empty() {
        return Vec::new();
    }
    let margin_x = (CARD_MARGIN_X * ctx.scale).round();
    let card_x = area.x + margin_x;
    let card_w = (area.w - 2.0 * margin_x).max(0.0);
    let output_x = block_output_x(area, ctx.scale);

    let visible = viewport.visible_range(area.h);
    let mut projected_rows: Vec<ProjectedRow> = Vec::new();

    // Pass 1: block surfaces, headers, banners; collect the projected rows.
    {
        let mut p = Painter::new(renderer, text_cache, out, ctx.theme, ctx.scale);
        for idx in visible {
            let entry = &viewport.entries[idx];
            let card_y = area.y + (entry.y_start - viewport.scroll_y);
            let card = Rect::new(card_x, card_y, card_w, entry.height);
            if entry.id == BlockId::RESTORED_SEPARATOR {
                if let Some(label) = ctx.restored_label {
                    render_restored_separator(&mut p, card, area, label);
                }
                continue;
            }
            let record = (entry.id != BlockId::BANNER)
                .then(|| find_record(ctx.records, entry.id.0))
                .flatten();
            draw_card(&mut p, ctx, viewport, entry, record, card);

            if let Some(rec) = record {
                let header = Rect::new(card.x, card.y, card.w, entry.header_height);
                render_block_header(&mut p, rec, entry, viewport, header, false, ctx, hits);
            }

            if entry.truncated {
                let pad_x = p.s(CARD_PAD_X);
                let banner_y = card.y
                    + entry.header_height
                    + if entry.header_height > 0.0 {
                        ctx.metrics.padding_top_px
                    } else {
                        0.0
                    };
                let banner = Rect::new(
                    card.x + pad_x,
                    banner_y,
                    (card.w - 2.0 * pad_x).max(0.0),
                    ctx.metrics.truncation_banner_px,
                );
                render_truncation_banner(&mut p, banner, area);
            }

            let body_clip = area.intersect(card).clip_array();
            for (abs_line, screen_y) in
                viewport.visible_rows_for_block(entry, area.y, area.h, ctx.metrics)
            {
                projected_rows.push(ProjectedRow {
                    abs_line,
                    x_px: output_x,
                    y_px: screen_y,
                    clip: body_clip,
                });
            }
        }
    }

    projected_rows
}

/// Pass 3 of block rendering (lock-free): paints the optional sticky header
/// over the scrolled output of a tall block.
pub fn render_blocks_sticky(
    viewport: &BlockViewport,
    ctx: &BlocksRenderContext<'_>,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
    out: &mut UiDrawList,
    hits: &mut Vec<HitRegion>,
) {
    let area = ctx.area;
    if area.is_empty() {
        return;
    }
    let margin_x = (CARD_MARGIN_X * ctx.scale).round();
    let card_x = area.x + margin_x;
    let card_w = (area.w - 2.0 * margin_x).max(0.0);
    if let Some(sticky_idx) = viewport.sticky_block(area.h) {
        let entry = &viewport.entries[sticky_idx];
        if let Some(rec) = find_record(ctx.records, entry.id.0) {
            out.finish_layer();
            let mut p = Painter::new(renderer, text_cache, out, ctx.theme, ctx.scale);
            let sticky = Rect::new(card_x, area.y, card_w, entry.header_height);
            render_block_header(&mut p, rec, entry, viewport, sticky, true, ctx, hits);
        }
    }
}

/// The surface of one block: level 1, `accent_soft` with a `focus` hairline
/// when selected, and a 2 px `error` accent on its left when it failed.
fn draw_card(
    p: &mut Painter,
    ctx: &BlocksRenderContext<'_>,
    viewport: &BlockViewport,
    entry: &BlockLayoutEntry,
    record: Option<&CommandRecord>,
    card: Rect,
) {
    let t = *p.tokens();
    let _ = record;
    // The selected block is a neutral tint across the view: no border.
    if viewport.selected == Some(entry.id) {
        p.rect(card, rgba(t.accent_soft, 1.0), None, 0.0, ctx.area);
    }
    // A hairline in the gap above every block but the first.
    if entry.y_start > ctx.metrics.block_gap_px + 0.5 {
        let line = p.hairline();
        let pad = p.s(CARD_PAD_X);
        let y = (card.y - ctx.metrics.block_gap_px * 0.5).floor();
        p.rect(
            Rect::new(card.x + pad, y, (card.w - pad * 2.0).max(0.0), line),
            rgba(t.border, 1.0),
            None,
            0.0,
            ctx.area,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn render_block_header(
    p: &mut Painter,
    rec: &CommandRecord,
    entry: &BlockLayoutEntry,
    viewport: &BlockViewport,
    rect: Rect,
    is_sticky: bool,
    ctx: &BlocksRenderContext<'_>,
    hits: &mut Vec<HitRegion>,
) {
    let t = *p.tokens();
    let area = ctx.area;
    let pad_x = p.s(CARD_PAD_X);

    // The sticky header covers the scrolled output: raised, with a hairline
    // under it.
    if is_sticky {
        let surface = if viewport.selected == Some(entry.id) {
            t.accent_soft
        } else {
            p.theme.background
        };
        p.rect(rect, rgba(surface, 1.0), None, 0.0, area);
        let line = p.hairline();
        p.rect(
            Rect::new(rect.x, rect.bottom() - line, rect.w, line),
            rgba(t.border, 1.0),
            None,
            0.0,
            area,
        );
    }

    // Header click region (before the buttons, so they win hit-testing).
    let visible_header = rect.intersect(area);
    if !visible_header.is_empty() {
        hits.push(HitRegion {
            id: WidgetId::BlockHeader(rec.id),
            rect: visible_header,
            cursor: CursorIcon::Pointer,
            tooltip: None,
            enabled: true,
        });
    }

    let top = p.s(SPACE[3]);
    let meta_h = p.s(CAPTION.line_height + SPACE[1] * 2.0);
    let cmd_h = p.s(MONO.line_height);
    let inner_x = rect.x + pad_x;
    let inner_w = (rect.w - 2.0 * pad_x).max(0.0);
    let meta = Rect::new(inner_x, rect.y + top, inner_w, meta_h);
    let cmd_rect = Rect::new(inner_x, meta.bottom() + p.s(SPACE[1]), inner_w, cmd_h);
    let clip = rect.intersect(area);
    let gap = p.s(SPACE[3]);
    let muted = rgba(t.text_muted, 1.0);

    // Right of the metadata row, right to left: status badge, duration,
    // local start time.
    let mut right = meta.right();
    let (badge_icon, badge_txt, tone) = exit_badge(rec.state, rec.exit_code);
    let badge_w = widgets::badge_width(p, badge_icon, &badge_txt);
    right -= badge_w;
    widgets::badge(p, right, meta.y, badge_icon, &badge_txt, tone, clip);

    let caption_mono = TypeStyle {
        font: UiFont::Mono,
        ..CAPTION
    };
    let duration = rec.duration.or(if rec.state == CommandState::Running {
        ctx.running_elapsed
    } else {
        None
    });
    if let Some(d) = duration {
        let shaped = p.styled(&format_duration(d), caption_mono, None);
        right -= gap + shaped.width.ceil();
        p.emit_centered_y(&shaped, right, meta.y, meta.h, muted, clip);
    }
    let time = local_time_string(rec.started_at, ctx.utc_offset_secs);
    let shaped_time = p.styled(&time, caption_mono, None);
    right -= gap + shaped_time.width.ceil();
    p.emit_centered_y(&shaped_time, right, meta.y, meta.h, muted, clip);
    // A restored block that was running when the session was saved (SPEC 14).
    if let RecordOrigin::Restored {
        interrupted: Some(cause),
    } = rec.origin
    {
        let max = (right - gap - meta.x).max(0.0) * 0.5;
        let shaped = p.styled(cause.label(), CAPTION, Some(max));
        right -= gap + shaped.width.ceil();
        p.emit_centered_y(&shaped, right, meta.y, meta.h, rgba(t.warning, 1.0), clip);
        // «Rerun»: the command goes to the input editor, not run.
        if rec.command.is_some() {
            let id = WidgetId::BlockRerun(rec.id);
            let label = p.styled("Rerun", CAPTION, None);
            let icon_px = p.s(ICON_SM);
            let w = icon_px + p.s(SPACE[1]) + label.width.ceil();
            right -= gap + w;
            let hovered = ctx.hovered == Some(id);
            let color = rgba(t.accent, if hovered { 1.0 } else { 0.85 });
            p.icon(
                Icon::RotateCcw,
                Rect::new(right, meta.y, icon_px, meta.h),
                icon_px,
                color,
                clip,
            );
            p.emit_centered_y(
                &label,
                right + icon_px + p.s(SPACE[1]),
                meta.y,
                meta.h,
                color,
                clip,
            );
            let rect = Rect::new(right, meta.y, w, meta.h).intersect(area);
            if !rect.is_empty() {
                hits.push(HitRegion {
                    id,
                    rect,
                    cursor: CursorIcon::Pointer,
                    tooltip: Some("Put the command in the editor".into()),
                    enabled: true,
                });
            }
        }
    }

    // Left: abbreviated cwd, branch chip, and `N lines hidden` when
    // collapsed.
    let mut x = meta.x;
    let left_max = (right - gap - x).max(0.0);
    if let Some(cwd) = rec.cwd.as_deref() {
        let cwd_text = abbreviate_cwd(cwd, ctx.home, 38);
        if !cwd_text.is_empty() {
            let style = TypeStyle {
                weight: WEIGHT_MEDIUM,
                ..LABEL
            };
            let shaped = p.styled(&cwd_text, style, Some((left_max * 0.6).max(40.0)));
            p.emit_centered_y(&shaped, x, meta.y, meta.h, muted, clip);
            x += shaped.width.ceil() + gap;
        }
    }
    if let Some(branch) = viewport.git_branch(entry.id)
        && !branch.is_empty()
        && right - x > p.s(SPACE[7]) * 2.0
    {
        let chip = widgets::chip(
            p,
            x,
            meta.y,
            Some(Icon::GitBranch),
            branch,
            t.chip_branch,
            clip,
        );
        x = chip.right() + gap;
    }
    if viewport.is_collapsed(entry.id) && right - x > p.s(SPACE[7]) * 2.0 {
        let icon_px = p.s(ICON_SM);
        p.icon(
            Icon::ChevronRight,
            Rect::new(x, meta.y, icon_px, meta.h),
            icon_px,
            muted,
            clip,
        );
        x += icon_px + p.s(SPACE[2]);
        let label = p.styled(
            &hidden_lines_label(entry.output_lines),
            CAPTION,
            Some((right - gap - x).max(0.0)),
        );
        p.emit_centered_y(&label, x, meta.y, meta.h, muted, clip);
    }

    // The command (MONO), or a muted placeholder.
    let (cmd_display, cmd_color) = match rec.command.as_deref().map(str::trim) {
        Some(cmd) if !cmd.is_empty() => (cmd.replace('\n', " ↵ "), p.fg(1.0)),
        _ => ("(command)".to_owned(), muted),
    };
    let cmd_style = TypeStyle {
        weight: WEIGHT_MEDIUM,
        ..MONO
    };
    let shaped_cmd = p.styled(&cmd_display, cmd_style, Some(cmd_rect.w));
    p.emit_centered_y(
        &shaped_cmd,
        cmd_rect.x,
        cmd_rect.y,
        cmd_rect.h,
        cmd_color,
        clip,
    );

    // Floating actions: a level 2 capsule at the top right, while the block
    // is hovered or selected.
    let pointer_over = ctx.hovered_block == Some(entry.id);
    if actions_visible(rec.id, viewport.selected, ctx.hovered, pointer_over) {
        render_actions(p, rec, entry, viewport, cmd_rect, ctx, hits);
    }
}

/// The copy command / copy output / re-run / collapse capsule.
fn render_actions(
    p: &mut Painter,
    rec: &CommandRecord,
    entry: &BlockLayoutEntry,
    viewport: &BlockViewport,
    cmd_rect: Rect,
    ctx: &BlocksRenderContext<'_>,
    hits: &mut Vec<HitRegion>,
) {
    let t = *p.tokens();
    let collapsed = viewport.is_collapsed(entry.id);
    let buttons = [
        (WidgetId::BlockCopyCmd(rec.id), Icon::Copy, "Copy command"),
        (WidgetId::BlockCopyOut(rec.id), Icon::File, "Copy output"),
        (
            WidgetId::BlockRerun(rec.id),
            Icon::RotateCcw,
            "Re-run command",
        ),
        (
            WidgetId::BlockToggleCollapse(rec.id),
            if collapsed {
                Icon::ChevronRight
            } else {
                Icon::ChevronDown
            },
            if collapsed {
                "Expand output"
            } else {
                "Collapse output"
            },
        ),
    ];
    let btn = p.s(ACTION_BUTTON);
    let pad = p.s(SPACE[1]);
    let w = btn * buttons.len() as f32 + pad * 2.0;
    let h = btn + pad * 2.0;
    let capsule = Rect::new(
        cmd_rect.right() - w,
        cmd_rect.y + ((cmd_rect.h - h) * 0.5).floor(),
        w,
        h,
    );
    let style = p.design.elevation(Elevation::Floating);
    let radius = p.s(RADIUS_MD);
    p.surface(capsule, &style, radius, ctx.area);
    let icon_px = p.s(ICON_SM);
    for (i, (wid, icon, tip)) in buttons.into_iter().enumerate() {
        let slot = Rect::new(capsule.x + pad + btn * i as f32, capsule.y + pad, btn, btn);
        let copied = ctx.copied_widget == Some(wid);
        let hovered = ctx.hovered == Some(wid);
        if hovered {
            let tint = p.fg(StateAlpha::HOVER + StateAlpha::HOVER);
            let r = p.s(RADIUS_SM);
            p.rect(slot, tint, None, r, ctx.area);
        }
        let (icon, color) = if copied {
            (Icon::Check, rgba(t.success, 1.0))
        } else if hovered {
            (icon, p.fg(1.0))
        } else {
            (icon, rgba(t.text_muted, 1.0))
        };
        p.icon(icon, slot, icon_px, color, ctx.area);
        let hit = slot.intersect(ctx.area);
        if !hit.is_empty() {
            hits.push(HitRegion {
                id: wid,
                rect: hit,
                cursor: CursorIcon::Pointer,
                tooltip: Some(tip.to_owned()),
                enabled: true,
            });
        }
    }
}

/// The `Session restored · <date>` band (SPEC 14), drawn like the
/// truncation banner: over the blocks, or over the blank line after the
/// restored output in classic mode.
pub fn render_restored_separator(p: &mut Painter, rect: Rect, clip: Rect, label: &str) {
    if rect.is_empty() {
        return;
    }
    let t = *p.tokens();
    let radius = p.s(RADIUS_SM);
    p.rect(
        rect,
        rgba(t.text_muted, StateAlpha::HOVER),
        None,
        radius,
        clip,
    );
    let pad = p.s(SPACE[3]);
    let icon_px = p.s(ICON_SM);
    let color = rgba(t.text_muted, 1.0);
    p.icon(
        Icon::History,
        Rect::new(rect.x + pad, rect.y, icon_px, rect.h),
        icon_px,
        color,
        clip,
    );
    let x = rect.x + pad + icon_px + p.s(SPACE[2]);
    let msg = p.styled(label, CAPTION, Some((rect.right() - x - pad).max(40.0)));
    p.emit_centered_y(&msg, x, rect.y, rect.h, color, clip);
}

fn render_truncation_banner(p: &mut Painter, rect: Rect, area: Rect) {
    if rect.is_empty() {
        return;
    }
    let t = *p.tokens();
    let radius = p.s(RADIUS_SM);
    p.rect(
        rect,
        rgba(t.warning, StateAlpha::SELECTED),
        None,
        radius,
        area,
    );
    let pad = p.s(SPACE[3]);
    let icon_px = p.s(ICON_SM);
    let color = rgba(t.warning, 1.0);
    p.icon(
        Icon::Warning,
        Rect::new(rect.x + pad, rect.y, icon_px, rect.h),
        icon_px,
        color,
        area,
    );
    let x = rect.x + pad + icon_px + p.s(SPACE[2]);
    let msg = p.styled(
        "Output truncated (evicted from scrollback)",
        CAPTION,
        Some((rect.right() - x).max(40.0)),
    );
    p.emit_centered_y(&msg, x, rect.y, rect.h, color, area);
}

fn find_record(records: &VecDeque<CommandRecord>, id: u64) -> Option<&CommandRecord> {
    // Records are ordered by strictly increasing `id`, so binary search is O(log N).
    records
        .binary_search_by_key(&id, |r| r.id)
        .ok()
        .and_then(|idx| records.get(idx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_duration_compactly() {
        assert_eq!(format_duration(Duration::from_millis(42)), "42ms");
        assert_eq!(format_duration(Duration::from_millis(1_500)), "1.5s");
        assert_eq!(format_duration(Duration::from_secs(125)), "2m 05s");
    }

    #[test]
    fn badge_is_a_check_or_a_cross_with_the_exit_code() {
        assert_eq!(
            exit_badge(CommandState::Succeeded, Some(0)),
            (Some(Icon::Check), String::new(), Tone::Success)
        );
        assert_eq!(
            exit_badge(CommandState::Failed, Some(2)),
            (Some(Icon::Close), "2".to_owned(), Tone::Error)
        );
        assert_eq!(
            exit_badge(CommandState::Interrupted, Some(130)),
            (Some(Icon::Close), "130".to_owned(), Tone::Error)
        );
        assert_eq!(
            exit_badge(CommandState::Running, None),
            (None, "running".to_owned(), Tone::Neutral)
        );
        assert!(failed(CommandState::Failed) && failed(CommandState::Interrupted));
        assert!(!failed(CommandState::Succeeded) && !failed(CommandState::Running));
    }

    #[test]
    fn actions_show_on_hover_selection_or_pointer_over_the_block() {
        assert!(!actions_visible(5, None, None, false));
        assert!(actions_visible(5, Some(BlockId(5)), None, false));
        assert!(actions_visible(5, None, None, true));
        assert!(actions_visible(
            5,
            None,
            Some(WidgetId::BlockHeader(5)),
            false
        ));
        assert!(actions_visible(
            5,
            None,
            Some(WidgetId::BlockRerun(5)),
            false
        ));
        assert!(!actions_visible(
            5,
            Some(BlockId(6)),
            Some(WidgetId::BlockHeader(6)),
            false
        ));
    }

    #[test]
    fn hidden_lines_label_counts() {
        assert_eq!(hidden_lines_label(1), "1 line hidden");
        assert_eq!(hidden_lines_label(42), "42 lines hidden");
        assert_eq!(hidden_lines_label(0), "0 lines hidden");
    }

    #[test]
    fn block_pad_x_matches_output_origin_and_reduces_columns() {
        let scale = 1.0;
        let pad = block_pad_x_px(scale);
        assert_eq!(pad, CARD_MARGIN_X + CARD_PAD_X);
        let area = Rect::new(10.0, 0.0, 800.0, 600.0);
        assert_eq!(block_output_x(area, scale), area.x + pad);
        let cell = crate::renderer::CellMetrics {
            width: 8.0,
            height: 16.0,
            baseline: 12.0,
            underline_pos: 14.0,
            underline_thickness: 1.0,
            strikeout_pos: 8.0,
        };
        let classic = crate::session::TermSize::from_pixels(
            800,
            600,
            cell,
            8.0,
            crate::renderer::ViewportInsets::default(),
        );
        let extra = (pad - 8.0).max(0.0);
        let block_insets = crate::renderer::ViewportInsets {
            left: extra,
            right: extra,
            ..Default::default()
        };
        let blocks = crate::session::TermSize::from_pixels(800, 600, cell, 8.0, block_insets);
        assert!(blocks.cols < classic.cols);
        assert_eq!(blocks.rows, classic.rows);
        assert!((blocks.cols as f32) * cell.width + 2.0 * pad <= 800.0);
    }
}
