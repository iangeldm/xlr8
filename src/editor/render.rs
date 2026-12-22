//! GPU rendering for the built-in multiline input editor and its
//! `DirectCommand` strip (SPEC 08). SPEC 12: the editor is docked to the
//! bottom across the full width, on the terminal background with a hairline
//! on top, with a prompt row of bordered chips (cwd, branch, last command
//! status) and a 24 px strip while a command runs.

use std::path::Path;

use winit::window::CursorIcon;

use std::time::Duration;

use crate::blocks::render::format_duration;
use crate::config::theme::Theme;
use crate::renderer::Renderer;
use crate::shell::profiles::{Profile, ShellKind};
use crate::shell::record::CommandState;
use crate::ui::anim::{self, AnimKey, AnimationMap};
use crate::ui::design::{CAPTION, ICON_SM, SPACE, TypeStyle, metric_statusbar_h};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::primitives::{RectInstance, UiDrawList};
use crate::ui::state::{HitRegion, WidgetId};
use crate::ui::statusbar::{abbreviate_cwd, profile_icon};
use crate::ui::text::{TextCache, UiFont};
use crate::ui::widgets::{self, Painter};

use super::highlight::{CommandIndex, HighlightSpan, TokenKind, highlight_command};
use super::{CompletionProvider, InputEditor, ViewFit};

/// Gap around the card: to the window sides, the blocks and the status bar.
const MARGIN: f32 = SPACE[3];
/// Prompt row: one chip high (a `CAPTION` line plus 2 px above and below).
fn prompt_row_h() -> f32 {
    SPACE[1] * 2.0 + CAPTION.line()
}
const PAD_X: f32 = SPACE[4];
const PAD_Y: f32 = SPACE[3];
const PROMPT_GAP: f32 = SPACE[2];
/// The strip that replaces the card while a command runs.
fn direct_strip_h() -> f32 {
    metric_statusbar_h()
}

/// Computed geometry of the rendered input editor panel (physical pixels).
#[derive(Debug, Clone, Copy, Default)]
#[allow(dead_code)]
pub struct EditorLayout {
    pub panel_rect: Rect,
    pub text_rect: Rect,
    pub line_height_px: f32,
    pub cell_width_px: f32,
    pub visible_lines: usize,
    pub scroll_line: usize,
    pub scroll_x: f32,
}

/// Inputs required to render the input editor panel for one frame.
#[allow(dead_code)]
pub struct EditorRenderContext<'a> {
    pub area: Rect,
    pub profile: Option<&'a Profile>,
    pub cwd: Option<&'a Path>,
    pub home: Option<&'a Path>,
    pub git_branch: Option<&'a str>,
    pub shell: ShellKind,
    pub max_height_lines: usize,
    pub font_size_px: f32,
    pub line_height_px: f32,
    pub cell_width_px: f32,
    pub scale: f32,
    pub theme: &'a Theme,
    pub command_index: &'a CommandIndex,
    /// Last finished command of the tab: explicit paths are checked again
    /// after it.
    pub finished_command: Option<u64>,
    pub completion_provider: &'a dyn CompletionProvider,
    /// Git root of the tab (project bonus of the ghost text).
    pub project: Option<&'a Path>,
    /// Ghost text allowed: `InputMode::Editor` and no popup open (SPEC 09).
    pub ghost_enabled: bool,
    pub dimmed_direct: bool,
    pub running_elapsed: Option<&'a str>,
    pub hovered: Option<WidgetId>,
    pub cursor_visible: bool,
    /// The editor has the keyboard (window focused, nothing else open): it
    /// shows the focus ring.
    pub focused: bool,
    /// Last finished command of the tab: state, exit code and duration.
    pub last_status: Option<(CommandState, Option<i32>, Option<Duration>)>,
}

/// Colored text segment produced for one rendered editor line.
#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)]
pub struct StyledSegment {
    pub text: String,
    pub color: [f32; 4],
    pub is_ghost: bool,
}

/// Computes the physical pixel height of the input editor panel.
#[allow(dead_code)]
pub fn compute_editor_height_px(
    line_count: usize,
    max_height_lines: usize,
    line_height_px: f32,
    scale: f32,
    dimmed_direct: bool,
) -> f32 {
    let margins = (MARGIN * scale).round() * 2.0;
    if dimmed_direct {
        return (direct_strip_h() * scale).round() + margins;
    }
    let pad_y = (PAD_Y * scale).round();
    let prompt_h = (prompt_row_h() * scale).round();
    let prompt_gap = (PROMPT_GAP * scale).round();
    let visible = line_count.clamp(1, max_height_lines.max(1)) as f32;
    (margins + pad_y + prompt_h + prompt_gap + visible * line_height_px + pad_y).round()
}

/// Maps a physical pixel position `(px, py)` inside `layout.text_rect` to a
/// 0-based `(logical_line, char_col)` pair for mouse click/drag selection.
/// Outside of it (a drag) the position is out of view too, so the view
/// scrolls after the cursor.
#[allow(dead_code)]
pub fn hit_test_line_col(layout: &EditorLayout, px: f32, py: f32) -> (usize, usize) {
    let row = if layout.line_height_px > 0.0 {
        ((py - layout.text_rect.y) / layout.line_height_px)
            .floor()
            .clamp(-1.0, layout.visible_lines as f32) as isize
    } else {
        0
    };
    let line = layout.scroll_line.saturating_add_signed(row);
    let rel_x = (px - layout.text_rect.x + layout.scroll_x).max(0.0);
    let col = if layout.cell_width_px > 0.0 {
        (rel_x / layout.cell_width_px).round() as usize
    } else {
        0
    };
    (line, col)
}

/// Resolves the theme RGBA color for a lexical [`TokenKind`].
#[allow(dead_code)]
pub fn token_color(kind: TokenKind, theme: &Theme) -> [f32; 4] {
    match kind {
        TokenKind::CommandValid => rgba(theme.ui.success, 1.0),
        TokenKind::CommandInvalid => rgba(theme.ui.error, 1.0),
        TokenKind::Flag => rgba(theme.ui.accent, 1.0),
        TokenKind::StringLiteral => rgba(theme.ui.warning, 1.0),
        TokenKind::Operator => rgba(theme.ui.text_muted, 1.0),
        TokenKind::Plain => rgba(theme.foreground, 1.0),
    }
}

/// Splits one logical line `[line_start..line_end)` into colored segments using
/// `spans`, appending optional `ghost_text` in `theme.ui.text_muted` right after
/// `cursor_byte` when the cursor lies at the end of this line.
#[allow(dead_code)]
pub fn build_line_segments(
    full_text: &str,
    line_start: usize,
    line_end: usize,
    spans: &[HighlightSpan],
    cursor_byte: usize,
    ghost_text: Option<&str>,
    theme: &Theme,
) -> Vec<StyledSegment> {
    let mut segments = Vec::new();
    let mut pos = line_start;
    let plain = rgba(theme.foreground, 1.0);

    for span in spans {
        if span.byte_end <= line_start {
            continue;
        }
        if span.byte_start >= line_end {
            break;
        }
        let s_start = span.byte_start.max(line_start);
        let s_end = span.byte_end.min(line_end);
        if s_start > pos {
            segments.push(StyledSegment {
                text: full_text[pos..s_start].to_owned(),
                color: plain,
                is_ghost: false,
            });
        }
        if s_end > s_start {
            segments.push(StyledSegment {
                text: full_text[s_start..s_end].to_owned(),
                color: token_color(span.kind, theme),
                is_ghost: false,
            });
        }
        pos = s_end;
    }

    if pos < line_end {
        segments.push(StyledSegment {
            text: full_text[pos..line_end].to_owned(),
            color: plain,
            is_ghost: false,
        });
    }

    if let Some(ghost) = ghost_text
        && !ghost.is_empty()
        && cursor_byte == line_end
    {
        let first_line = ghost.split('\n').next().unwrap_or("");
        if !first_line.is_empty() {
            segments.push(StyledSegment {
                text: first_line.to_owned(),
                color: rgba(theme.ui.text_muted, 1.0),
                is_ghost: true,
            });
        }
    }

    segments
}

/// Renders either the active multiline input editor or its dimmed
/// `DirectCommand` bar into `out`, appending hit regions to `hits`.
#[allow(dead_code)]
/// `caret_motion` (with `ui.smooth_cursor`): the animation map, the tab id
/// and the frame time; the caret slides to its new place (SPEC 12).
pub fn render_editor(
    editor: &mut InputEditor,
    ctx: &EditorRenderContext<'_>,
    caret_motion: Option<(&mut AnimationMap, u64, std::time::Instant)>,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
    out: &mut UiDrawList,
    hits: &mut Vec<HitRegion>,
) -> EditorLayout {
    if ctx.area.is_empty() {
        return EditorLayout::default();
    }
    // Docked to the bottom across the full width, on the terminal
    // background, set apart from the blocks by a hairline on top.
    let margin = (MARGIN * ctx.scale).round();
    let panel = Rect::new(
        ctx.area.x + margin,
        ctx.area.y + margin,
        (ctx.area.w - margin * 2.0).max(0.0),
        (ctx.area.h - margin * 2.0).max(0.0),
    );
    if panel.is_empty() {
        return EditorLayout::default();
    }
    {
        let mut p = Painter::new(renderer, text_cache, out, ctx.theme, ctx.scale);
        let t = *p.tokens();
        p.base(ctx.area, rgba(ctx.theme.background, 1.0), ctx.area);
        let line = p.hairline();
        let top = Rect::new(ctx.area.x, ctx.area.y, ctx.area.w, line);
        p.with_lines(|p| p.rect(top, rgba(t.border, 1.0), None, 0.0, ctx.area));
        if ctx.dimmed_direct {
            render_direct_strip(&mut p, panel, ctx, hits);
        }
    }

    if ctx.dimmed_direct {
        return EditorLayout {
            panel_rect: panel,
            text_rect: Rect::default(),
            line_height_px: ctx.line_height_px,
            cell_width_px: ctx.cell_width_px,
            visible_lines: 0,
            scroll_line: 0,
            scroll_x: 0.0,
        };
    }

    let pad_x = (PAD_X * ctx.scale).round();
    let pad_y = (PAD_Y * ctx.scale).round();
    let prompt_h = (prompt_row_h() * ctx.scale).round();
    let prompt_gap = (PROMPT_GAP * ctx.scale).round();

    // 1. Prompt row: chips for the cwd, the branch and the last command.
    let prompt_rect = Rect::new(
        panel.x + pad_x,
        panel.y + pad_y,
        (panel.w - 2.0 * pad_x).max(0.0),
        prompt_h,
    );
    {
        let mut p = Painter::new(renderer, text_cache, out, ctx.theme, ctx.scale);
        render_prompt_row(&mut p, prompt_rect, ctx);
    }

    // 2. Text editing region.
    let text_y = prompt_rect.bottom() + prompt_gap;
    let text_h = (panel.bottom() - pad_y - text_y).max(ctx.line_height_px);
    let text_rect = Rect::new(
        panel.x + pad_x,
        text_y,
        (panel.w - 2.0 * pad_x).max(0.0),
        text_h,
    );

    hits.push(HitRegion {
        id: WidgetId::InputEditor,
        rect: text_rect,
        cursor: CursorIcon::Text,
        tooltip: None,
        enabled: true,
    });

    let max_vis = ctx.max_height_lines.max(1);
    let caret_w = (2.0 * ctx.scale).round().max(1.5);
    let total_lines = editor.line_count();
    let visible_lines = total_lines.clamp(1, max_vis);
    let (cursor_line, cursor_col) = editor.cursor_line_col();
    let cursor_byte = editor.cursor();
    let (cursor_line_start, _) = editor.line_byte_bounds(cursor_line);
    let mut measure = |text: &str| {
        measure_prefix_width(
            text,
            ctx.font_size_px,
            ctx.cell_width_px,
            renderer,
            text_cache,
        )
    };
    let cursor_x = measure(&editor.text()[cursor_line_start..cursor_byte])
        .max(cursor_col as f32 * ctx.cell_width_px * 0.5);
    // Only a scrolled view needs to know whether everything fits.
    let content_w = if editor.scroll_x() > 0.0 {
        measure(longest_line(editor.text()))
    } else {
        0.0
    };
    let scrolled_from = editor.scroll_x();
    editor.update_view(ViewFit {
        cursor_x,
        content_w,
        view_w: (text_rect.w - caret_w).max(0.0),
        cell_w: ctx.cell_width_px,
        max_lines: max_vis,
    });
    let scroll_line = editor.scroll_line();
    let scroll_x = editor.scroll_x();
    // Where the text of every line starts.
    let text_x = text_rect.x - scroll_x;

    editor.path_checks.update(
        &editor.text,
        ctx.cwd,
        ctx.finished_command,
        ctx.shell,
        ctx.command_index,
    );
    let spans = highlight_command(editor.text(), ctx.command_index, ctx.shell, ctx.cwd);
    let ghost_text = if ctx.ghost_enabled {
        let snapshot = editor.snapshot(
            ctx.cwd.map(Path::to_path_buf),
            ctx.project.map(Path::to_path_buf),
            ctx.shell,
        );
        ctx.completion_provider.ghost_text(&snapshot)
    } else {
        None
    };
    let selection = editor.selection_range();
    let clip = text_rect.clip_array();

    // Draw placeholder when completely empty and no ghost text.
    if editor.is_empty() && ghost_text.as_deref().is_none_or(str::is_empty) {
        let placeholder = "Type a command…";
        let shaped = text_cache
            .shape(
                renderer.fonts_mut(),
                placeholder,
                UiFont::Mono,
                ctx.font_size_px,
                400,
                Some(text_rect.w),
            )
            .clone();
        let py = text_rect.y + ((ctx.line_height_px - shaped.height) * 0.5).max(0.0);
        renderer.emit_ui_text(
            &shaped,
            [text_rect.x, py],
            rgba(ctx.theme.ui.text_muted, 0.7),
            clip,
            out,
        );
    }

    for vis_idx in 0..visible_lines {
        let line_idx = scroll_line + vis_idx;
        if line_idx >= total_lines {
            break;
        }
        let row_y = text_rect.y + vis_idx as f32 * ctx.line_height_px;
        let (line_start, line_end) = editor.line_byte_bounds(line_idx);

        // Selection highlight rectangle for this line.
        if let Some((sel_start, sel_end)) = selection {
            let ov_start = sel_start.max(line_start);
            let ov_end = sel_end.min(line_end);
            let includes_newline = sel_end > line_end && sel_start <= line_end;
            if ov_start < ov_end || includes_newline {
                let x0 = text_x
                    + measure_prefix_width(
                        &editor.text()[line_start..ov_start],
                        ctx.font_size_px,
                        ctx.cell_width_px,
                        renderer,
                        text_cache,
                    );
                let mut x1 = text_x
                    + measure_prefix_width(
                        &editor.text()[line_start..ov_end],
                        ctx.font_size_px,
                        ctx.cell_width_px,
                        renderer,
                        text_cache,
                    );
                if includes_newline {
                    x1 += ctx.cell_width_px * 0.6;
                }
                let mut sel_rect = RectInstance::solid(
                    [x0, row_y],
                    [(x1 - x0).max(2.0), ctx.line_height_px],
                    rgba(ctx.theme.selection_background, 0.55),
                );
                sel_rect.clip = clip;
                out.push_rect(sel_rect);
            }
        }

        // Colored text segments + optional ghost text.
        let line_ghost = if line_idx == cursor_line {
            ghost_text.as_deref()
        } else {
            None
        };
        // A suggestion before the closing quote takes its place.
        let shown_end = match line_ghost {
            Some(ghost) if !ghost.is_empty() => cursor_byte,
            _ => line_end,
        };
        let segments = build_line_segments(
            editor.text(),
            line_start,
            shown_end,
            &spans,
            cursor_byte,
            line_ghost,
            ctx.theme,
        );

        let mut pen_x = text_x;
        for seg in &segments {
            if seg.text.is_empty() {
                continue;
            }
            let shaped = text_cache
                .shape(
                    renderer.fonts_mut(),
                    &seg.text,
                    UiFont::Mono,
                    ctx.font_size_px,
                    400,
                    None,
                )
                .clone();
            let py = row_y + ((ctx.line_height_px - shaped.height) * 0.5).max(0.0);
            renderer.emit_ui_text(&shaped, [pen_x, py], seg.color, clip, out);
            pen_x += shaped.width;
        }
    }

    // Store cursor rect (used by SPEC 09 completion popup) and draw caret.
    // Out of view (the wheel scrolled), the popup stays at the nearest row.
    let cursor_row = cursor_line
        .saturating_sub(scroll_line)
        .min(visible_lines - 1);
    let cursor_rect = Rect::new(
        text_x + cursor_x,
        text_rect.y + cursor_row as f32 * ctx.line_height_px,
        caret_w,
        ctx.line_height_px,
    );
    editor.set_cursor_pixel_rect(cursor_rect);

    let caret_pos = match caret_motion {
        Some((anims, tab, now)) => {
            let keys = (
                AnimKey::SmoothCursor((tab << 2) | 2),
                AnimKey::SmoothCursor((tab << 2) | 3),
            );
            // The text jumps when it scrolls, and the caret with it.
            let snap = !anims.has(keys.0) || scroll_x != scrolled_from;
            [
                anims.slide(keys.0, cursor_rect.x, anim::CURSOR, snap, now),
                anims.slide(keys.1, cursor_rect.y, anim::CURSOR, snap, now),
            ]
        }
        None => [cursor_rect.x, cursor_rect.y],
    };
    if ctx.cursor_visible && cursor_line >= scroll_line && cursor_line < scroll_line + visible_lines
    {
        let mut caret = RectInstance::solid(
            [
                caret_pos[0].round(),
                caret_pos[1].round() + (1.0 * ctx.scale).round(),
            ],
            [cursor_rect.w, (cursor_rect.h - 2.0 * ctx.scale).max(4.0)],
            rgba(ctx.theme.ui.accent, 1.0),
        );
        caret.clip = clip;
        out.push_rect(caret);
    }

    // Internal vertical scrollbar indicator when lines exceed max_height_lines.
    if total_lines > visible_lines {
        let bar_w = (3.0 * ctx.scale).round().max(2.0);
        let track_h = text_rect.h;
        let thumb_h = (track_h * (visible_lines as f32 / total_lines as f32))
            .max((16.0 * ctx.scale).round())
            .min(track_h);
        let max_scroll = (total_lines - visible_lines).max(1) as f32;
        let frac = (scroll_line as f32 / max_scroll).clamp(0.0, 1.0);
        let thumb_y = text_rect.y + frac * (track_h - thumb_h);
        let mut thumb = RectInstance::solid(
            [text_rect.right() - bar_w, thumb_y],
            [bar_w, thumb_h],
            rgba(ctx.theme.ui.border, 0.9),
        );
        thumb.radius = [bar_w * 0.5; 4];
        out.push_rect(thumb);
    }

    EditorLayout {
        panel_rect: panel,
        text_rect,
        line_height_px: ctx.line_height_px,
        cell_width_px: ctx.cell_width_px,
        visible_lines,
        scroll_line,
        scroll_x,
    }
}

/// Chips of the prompt row: profile icon and cwd, branch, and the status
/// of the last command (`✓ 1.2s`, `✗ 2 · 340ms`).
fn render_prompt_row(p: &mut Painter, rect: Rect, ctx: &EditorRenderContext<'_>) {
    if rect.is_empty() {
        return;
    }
    let t = *p.tokens();
    let gap = p.s(SPACE[2]);
    let clip = rect;
    let mut x = rect.x;
    let fg = t.chip_text;

    let cwd_text = ctx
        .cwd
        .map(|cwd| abbreviate_cwd(cwd, ctx.home, 48))
        .unwrap_or_default();
    let label = if cwd_text.is_empty() { "~" } else { &cwd_text };
    let chip = widgets::chip(
        p,
        x,
        rect.y,
        Some(profile_icon(ctx.profile)),
        label,
        fg,
        clip,
    );
    x = chip.right() + gap;

    if let Some(branch) = ctx.git_branch.filter(|b| !b.is_empty())
        && x < rect.right()
    {
        let chip = widgets::chip(
            p,
            x,
            rect.y,
            Some(Icon::GitBranch),
            branch,
            t.chip_branch,
            clip,
        );
        x = chip.right() + gap;
    }

    if let Some((state, code, duration)) = ctx.last_status
        && x < rect.right()
    {
        // An icon, not a Unicode mark (SPEC 12).
        let (icon, mark, color) = match state {
            CommandState::Succeeded => (Icon::Check, String::new(), t.success),
            CommandState::Failed | CommandState::Interrupted => {
                (Icon::Close, code.unwrap_or(1).to_string(), t.error)
            }
            CommandState::Running => return,
        };
        let label = match (duration, mark.is_empty()) {
            (Some(d), true) => format_duration(d),
            (Some(d), false) => format!("{mark} · {}", format_duration(d)),
            (None, _) => mark,
        };
        widgets::chip(p, x, rect.y, Some(icon), &label, color, clip);
    }
}

/// The 24 px strip shown instead of the card while a command runs without
/// the alternate screen: `Direct input · Ctrl+C interrupts`, the elapsed
/// time and a stop button. No spinner (it would animate forever).
fn render_direct_strip(
    p: &mut Painter,
    panel: Rect,
    ctx: &EditorRenderContext<'_>,
    hits: &mut Vec<HitRegion>,
) {
    let t = *p.tokens();
    let pad_x = p.s(PAD_X);
    let muted = rgba(t.text_muted, 1.0);
    let button = panel.h;
    let stop = Rect::new(panel.right() - button, panel.y, button, panel.h);
    let mut right = stop.x - p.s(SPACE[2]);
    if let Some(elapsed) = ctx.running_elapsed.filter(|e| !e.is_empty()) {
        let style = TypeStyle {
            font: UiFont::Mono,
            ..CAPTION
        };
        let shaped = p.styled(elapsed, style, None);
        right -= shaped.width.ceil();
        p.emit_centered_y(&shaped, right, panel.y, panel.h, muted, panel);
        right -= p.s(SPACE[3]);
    }
    let label = p.styled(
        "Direct input · Ctrl+C interrupts",
        CAPTION,
        Some((right - panel.x - pad_x).max(0.0)),
    );
    p.emit_centered_y(&label, panel.x + pad_x, panel.y, panel.h, muted, panel);

    let id = WidgetId::DirectCancel;
    let overlay = widgets::Interaction {
        hovered: ctx.hovered == Some(id),
        pressed: false,
    }
    .overlay();
    if overlay > 0.0 {
        p.rect(
            stop,
            rgba(t.error, overlay * 3.0),
            None,
            panel.h * 0.5,
            panel,
        );
    }
    let icon_px = p.s(ICON_SM);
    p.icon(Icon::Close, stop, icon_px, rgba(t.error, 1.0), panel);
    hits.push(HitRegion {
        id,
        rect: stop,
        cursor: CursorIcon::Pointer,
        tooltip: Some("Interrupt running command (Ctrl+C)".to_owned()),
        enabled: true,
    });
}

/// The widest line of `text`, counting two cells for what is not ASCII.
fn longest_line(text: &str) -> &str {
    let cells =
        |line: &&str| -> usize { line.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum() };
    text.split('\n').max_by_key(cells).unwrap_or_default()
}

fn measure_prefix_width(
    prefix: &str,
    font_size_px: f32,
    cell_width_px: f32,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
) -> f32 {
    if prefix.is_empty() {
        return 0.0;
    }
    let shaped = text_cache.shape(
        renderer.fonts_mut(),
        prefix,
        UiFont::Mono,
        font_size_px,
        400,
        None,
    );
    if shaped.width > 0.0 {
        shaped.width
    } else {
        prefix.chars().count() as f32 * cell_width_px
    }
}

// ---------------------------------------------------------------------------
// Document mode (SPEC 10): the `config.json` editor of the settings screen.

/// Geometry of the last drawn document (physical pixels).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DocLayout {
    pub text_rect: Rect,
    pub line_h: f32,
    pub cell_w: f32,
    pub first_line: usize,
    pub visible_lines: usize,
}

impl DocLayout {
    /// `(line, col)` under `(x, y)`, with the horizontal scroll `scroll_x`.
    pub fn hit(&self, x: f32, y: f32, scroll_x: f32) -> (usize, usize) {
        let row = if self.line_h > 0.0 {
            ((y - self.text_rect.y) / self.line_h).floor().max(0.0) as usize
        } else {
            0
        };
        let col = if self.cell_w > 0.0 {
            ((x - self.text_rect.x + scroll_x) / self.cell_w)
                .round()
                .max(0.0) as usize
        } else {
            0
        };
        (self.first_line + row, col)
    }
}

/// A diagnostic mark of the document: line and whether it is an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocMark {
    pub line: usize,
    pub error: bool,
}

/// Theme color of a JSON token.
pub fn json_color(kind: super::json::JsonKind, theme: &Theme) -> [f32; 4] {
    use super::json::JsonKind;
    match kind {
        JsonKind::Key => rgba(theme.ui.accent, 1.0),
        JsonKind::String => rgba(theme.ansi.green, 1.0),
        JsonKind::Number => rgba(theme.ansi.yellow, 1.0),
        JsonKind::Keyword => rgba(theme.ansi.cyan, 1.0),
        JsonKind::Punct => rgba(theme.ui.text_muted, 1.0),
        JsonKind::Invalid => rgba(theme.ui.error, 1.0),
    }
}

/// Draws `editor` as a document in `area`: line-number gutter, JSON
/// highlighting, selection, cursor, diagnostic dots and underlines, and
/// scroll on both axes. With `follow`, the scroll moves to keep the cursor
/// in view. Registers the text area as `WidgetId::JsonEditor`.
#[allow(clippy::too_many_arguments)]
pub fn render_document(
    editor: &mut InputEditor,
    scroll_x: &mut f32,
    follow: bool,
    marks: &[DocMark],
    focused: bool,
    area: Rect,
    theme: &Theme,
    scale: f32,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
    out: &mut UiDrawList,
    hits: &mut Vec<HitRegion>,
) -> DocLayout {
    let s = |v: f32| (v * scale).round();
    let clip = area;
    let px = (13.0 * scale).round().max(8.0);
    let zero = text_cache
        .shape(renderer.fonts_mut(), "0", UiFont::Mono, px, 400, None)
        .clone();
    let cell_w = zero.width.max(1.0);
    let line_h = zero.height.max(1.0);
    let text = editor.text().to_owned();
    let mut starts = vec![0usize];
    starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    let line_count = starts.len();
    let digits = line_count.to_string().len().max(3) as f32;
    let gutter_w = (digits * cell_w + s(20.0)).round();
    let pad = s(6.0);
    let text_rect = Rect::new(
        area.x + gutter_w + pad,
        area.y + pad,
        (area.w - gutter_w - pad * 2.0).max(0.0),
        (area.h - pad * 2.0).max(0.0),
    );
    let visible = ((text_rect.h / line_h).floor() as usize).max(1);

    // Scroll: vertical through the editor, horizontal here.
    if follow {
        editor.ensure_cursor_visible(visible);
    }
    let max_first = line_count.saturating_sub(visible);
    if editor.scroll_line() > max_first {
        editor.set_scroll_line(max_first);
    }
    let first = editor.scroll_line();
    let (cur_line, cur_col) = editor.cursor_line_col();
    if follow {
        let cx = cur_col as f32 * cell_w;
        if cx < *scroll_x {
            *scroll_x = (cx - cell_w * 4.0).max(0.0);
        } else if cx > *scroll_x + text_rect.w - cell_w * 2.0 {
            *scroll_x = cx - text_rect.w + cell_w * 6.0;
        }
    }
    *scroll_x = scroll_x.max(0.0);

    // Background and gutter.
    for (rect, color) in [
        (area, rgba(theme.background, 1.0)),
        (
            Rect::new(area.x, area.y, gutter_w, area.h),
            rgba(theme.foreground, 0.04),
        ),
    ] {
        out.push_rect(RectInstance {
            pos: [rect.x, rect.y],
            size: [rect.w, rect.h],
            color,
            border_color: [0.0; 4],
            clip: clip.clip_array(),
            radius: [0.0; 4],
            border_width: 0.0,
            shadow_blur: 0.0,
            shadow_offset: [0.0; 2],
            shadow_color: [0.0; 4],
        });
    }
    hits.push(HitRegion {
        id: WidgetId::JsonEditor,
        rect: Rect::new(area.x + gutter_w, area.y, area.w - gutter_w, area.h),
        cursor: CursorIcon::Text,
        tooltip: None,
        enabled: true,
    });

    let tokens = super::json::lex(&text);
    let selection = editor.selection_range();
    let col_of = |from: usize, to: usize| text[from..to].chars().count() as f32;
    let text_clip = text_rect.clip_array();
    let mut token_i = tokens.partition_point(|t| t.range.end <= starts[first.min(line_count - 1)]);
    for line in first..(first + visible).min(line_count) {
        let start = starts[line];
        let end = starts.get(line + 1).map_or(text.len(), |next| next - 1);
        let y = text_rect.y + (line - first) as f32 * line_h;
        let x0 = text_rect.x - *scroll_x;

        // Line number, error/warning dot.
        let number = text_cache
            .shape(
                renderer.fonts_mut(),
                &(line + 1).to_string(),
                UiFont::Mono,
                px,
                400,
                None,
            )
            .clone();
        let num_color = if line == cur_line {
            rgba(theme.foreground, 0.9)
        } else {
            rgba(theme.ui.text_muted, 1.0)
        };
        renderer.emit_ui_text(
            &number,
            [
                (area.x + gutter_w - s(8.0) - number.width).round(),
                y.round(),
            ],
            num_color,
            clip.clip_array(),
            out,
        );
        let mark = marks
            .iter()
            .filter(|m| m.line == line)
            .fold(None, |acc: Option<bool>, m| {
                Some(acc.unwrap_or(false) || m.error)
            });
        if let Some(error) = mark {
            let color = if error {
                rgba(theme.ui.error, 1.0)
            } else {
                rgba(theme.ui.warning, 1.0)
            };
            let d = s(6.0);
            out.push_rect(RectInstance {
                pos: [area.x + s(4.0), y + ((line_h - d) * 0.5).floor()],
                size: [d, d],
                color,
                border_color: [0.0; 4],
                clip: clip.clip_array(),
                radius: [d * 0.5; 4],
                border_width: 0.0,
                shadow_blur: 0.0,
                shadow_offset: [0.0; 2],
                shadow_color: [0.0; 4],
            });
            let indent = text[start..end].len() - text[start..end].trim_start().len();
            let ux = x0 + col_of(start, start + indent) * cell_w;
            let uw = (col_of(start + indent, end) * cell_w).max(cell_w);
            out.push_rect(RectInstance {
                pos: [ux, y + line_h - s(2.0)],
                size: [uw, s(1.0).max(1.0)],
                color,
                border_color: [0.0; 4],
                clip: text_clip,
                radius: [0.0; 4],
                border_width: 0.0,
                shadow_blur: 0.0,
                shadow_offset: [0.0; 2],
                shadow_color: [0.0; 4],
            });
        }

        // Selection.
        if let Some((a, b)) = selection
            && a <= end
            && b >= start
            && a != b
        {
            let from = a.max(start);
            let to = b.min(end);
            let mut w = col_of(from, to) * cell_w;
            if b > end {
                w += cell_w * 0.5; // the newline
            }
            out.push_rect(RectInstance {
                pos: [x0 + col_of(start, from) * cell_w, y],
                size: [w, line_h],
                color: rgba(theme.selection_background, 1.0),
                border_color: [0.0; 4],
                clip: text_clip,
                radius: [0.0; 4],
                border_width: 0.0,
                shadow_blur: 0.0,
                shadow_offset: [0.0; 2],
                shadow_color: [0.0; 4],
            });
        }

        // Tokens of this line (a string never spans lines in the lexer).
        while token_i < tokens.len() && tokens[token_i].range.start < end {
            let token = &tokens[token_i];
            if token.range.end > start {
                let from = token.range.start.max(start);
                let to = token.range.end.min(end);
                let tx = x0 + col_of(start, from) * cell_w;
                if to > from
                    && tx < text_rect.right()
                    && tx + col_of(from, to) * cell_w > text_rect.x
                {
                    let shaped = text_cache
                        .shape(
                            renderer.fonts_mut(),
                            &text[from..to],
                            UiFont::Mono,
                            px,
                            400,
                            None,
                        )
                        .clone();
                    renderer.emit_ui_text(
                        &shaped,
                        [tx.round(), y.round()],
                        json_color(token.kind, theme),
                        text_clip,
                        out,
                    );
                }
            }
            if token.range.end > end {
                break;
            }
            token_i += 1;
        }

        if focused && line == cur_line {
            let cx = x0 + cur_col as f32 * cell_w;
            out.push_rect(RectInstance {
                pos: [cx.round(), y],
                size: [s(2.0).max(1.0), line_h],
                color: rgba(theme.cursor, 1.0),
                border_color: [0.0; 4],
                clip: text_clip,
                radius: [0.0; 4],
                border_width: 0.0,
                shadow_blur: 0.0,
                shadow_offset: [0.0; 2],
                shadow_color: [0.0; 4],
            });
        }
    }

    DocLayout {
        text_rect,
        line_h,
        cell_w,
        first_line: first,
        visible_lines: visible,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::theme::{Theme, Variant};
    use crate::editor::EditorSnapshot;

    struct GhostMock;
    impl CompletionProvider for GhostMock {
        fn ghost_text(&self, snapshot: &EditorSnapshot) -> Option<String> {
            snapshot
                .text
                .starts_with("git st")
                .then(|| "atus --short".to_owned())
        }

        fn completions(&self, _snapshot: &EditorSnapshot) -> Vec<crate::editor::CompletionItem> {
            Vec::new()
        }
    }

    #[test]
    fn ghost_text_renders_in_ui_text_muted_after_cursor() {
        let theme = Theme::base(Variant::Dark);
        let idx = CommandIndex::from_entries(["git"]);
        let mut ed = InputEditor::new();
        ed.insert_str("git st");

        let provider = GhostMock;
        let snap = ed.snapshot(None, None, ShellKind::Bash);
        let ghost = provider.ghost_text(&snap);
        assert_eq!(ghost.as_deref(), Some("atus --short"));

        let spans = highlight_command(ed.text(), &idx, ShellKind::Bash, None);
        let segments = build_line_segments(
            ed.text(),
            0,
            ed.text().len(),
            &spans,
            ed.cursor(),
            ghost.as_deref(),
            &theme,
        );

        let ghost_seg = segments.iter().find(|s| s.is_ghost).expect("ghost segment");
        assert_eq!(ghost_seg.text, "atus --short");
        assert_eq!(ghost_seg.color, rgba(theme.ui.text_muted, 1.0));
        // Command token "git" is colored with ui.success.
        assert_eq!(segments[0].text, "git");
        assert_eq!(segments[0].color, rgba(theme.ui.success, 1.0));
    }

    #[test]
    fn compute_height_clamps_to_max_lines_and_handles_dimmed_mode() {
        let h1 = compute_editor_height_px(1, 8, 20.0, 1.0, false);
        let h4 = compute_editor_height_px(4, 8, 20.0, 1.0, false);
        let h8 = compute_editor_height_px(8, 8, 20.0, 1.0, false);
        let h20 = compute_editor_height_px(20, 8, 20.0, 1.0, false);
        assert!(h4 > h1);
        assert!(h8 > h4);
        assert_eq!(h8, h20, "height must clamp at max_height_lines");

        let dimmed = compute_editor_height_px(10, 8, 20.0, 1.0, true);
        assert!(dimmed < h4, "DirectCommand bar should stay compact");
        // The strip is a status bar high (28 px) with 8 px above and below.
        assert_eq!(dimmed, 44.0);
        assert_eq!(compute_editor_height_px(1, 8, 20.0, 1.5, true), 66.0);
        // One line: margins 16, padding 16, prompt 20, gap 4, the line 20.
        assert_eq!(h1, 76.0);
    }

    #[test]
    fn hit_test_maps_pixels_to_line_and_column() {
        let layout = EditorLayout {
            scroll_x: 0.0,
            panel_rect: Rect::new(0.0, 400.0, 800.0, 120.0),
            text_rect: Rect::new(12.0, 430.0, 776.0, 80.0),
            line_height_px: 20.0,
            cell_width_px: 10.0,
            visible_lines: 4,
            scroll_line: 2,
        };
        assert_eq!(hit_test_line_col(&layout, 12.0, 430.0), (2, 0));
        assert_eq!(hit_test_line_col(&layout, 62.0, 455.0), (3, 5));
        // Above the text (a drag): the line before the first shown.
        assert_eq!(hit_test_line_col(&layout, 0.0, 0.0), (1, 0));
    }

    #[test]
    fn a_click_on_scrolled_text_finds_its_character() {
        let layout = EditorLayout {
            text_rect: Rect::new(20.0, 100.0, 400.0, 40.0),
            line_height_px: 20.0,
            cell_width_px: 10.0,
            visible_lines: 2,
            scroll_line: 3,
            scroll_x: 250.0,
            ..EditorLayout::default()
        };
        // Cell 7 of the view is character 32 of the line.
        assert_eq!(hit_test_line_col(&layout, 20.0 + 70.0, 125.0), (4, 32));
        // A drag past an edge reaches what is out of view.
        assert_eq!(hit_test_line_col(&layout, 0.0, 110.0), (3, 23));
        assert_eq!(hit_test_line_col(&layout, 480.0, 90.0), (2, 71));
        assert_eq!(hit_test_line_col(&layout, 20.0, 500.0), (5, 25));
    }

    #[test]
    fn longest_line_counts_wide_characters() {
        assert_eq!(longest_line(""), "");
        assert_eq!(longest_line("ab\nabcd\nabc"), "abcd");
        assert_eq!(longest_line("abcde\n日本語"), "日本語");
    }
}
