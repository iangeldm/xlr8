//! The code viewer's body (SPEC 13): line numbers in a gutter, the text in
//! the user's monospace font, the current line and the selection. Only the
//! visible lines are shaped and painted; columns come from the font's
//! advance, so a line is cut to the visible columns before shaping.

use crate::files::columns::{self, Cell, cells};
use crate::files::indent::Indents;
use crate::files::wrap::Segment;
use crate::ui::icons::Icon;
use crate::ui::state::UiState;
use winit::window::CursorIcon;

use crate::config::theme::{ResolvedSyntax, ResolvedUiTokens, Rgb};
use crate::files::document::MAX_PAINTED_CHARS;
use crate::files::highlight::{StyledSpan, SyntaxColor};
use crate::lint::{Diagnostic, Severity};

use super::super::design::{SPACE, WEIGHT_REGULAR};

/// Weight of `markup.heading`.
const WEIGHT_BOLD: u16 = 700;
use super::super::layout::{Rect, rgba};
use super::super::state::{HitRegion, WidgetId};
use super::super::text::UiFont;
use super::super::widgets::Painter;
use super::swatches::{self, LineColors, drawn, edge, undrawn};
use super::{FileView, ViewerParams, push_text_hit};

/// Lines beyond the visible ones that the viewer models (highlight
/// requests ask for them ahead of the scroll).
pub const MARGIN_LINES: usize = 20;

/// The lines to model when `top` is the first visible one and `visible`
/// fit: the visible ones and [`MARGIN_LINES`] on each side.
pub fn modeled_range(top: f32, visible: f32, count: usize) -> std::ops::Range<usize> {
    let first = top.floor().max(0.0) as usize;
    let start = first.saturating_sub(MARGIN_LINES);
    let end = (first + visible.ceil() as usize + 1 + MARGIN_LINES).min(count);
    start.min(end)..end
}

/// A stretch of painted text in one color, starting at display column
/// `col`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub col: usize,
    pub text: String,
    pub color: SyntaxColor,
    pub bold: bool,
}

/// Display column of UTF-8 byte offset `byte` in `line`, expanding tabs to
/// `tab_size` stops.
pub fn column_of_byte_tab(line: &str, byte: usize, tab_size: usize) -> usize {
    columns::column_of_byte(line, byte, tab_size)
}

/// Display width of `line` in columns, expanding tabs to `tab_size` stops.
pub fn display_columns_tab(line: &str, tab_size: usize) -> usize {
    column_of_byte_tab(line, line.len(), tab_size)
}

/// Display column of 0-based character column `char_col` in `line`, expanding
/// tabs to `tab_size` stops.
pub fn char_col_to_display_col(line: &str, char_col: usize, tab_size: usize) -> usize {
    let byte = line
        .char_indices()
        .nth(char_col)
        .map_or(line.len(), |c| c.0);
    columns::column_of_byte(line, byte, tab_size)
}

/// Formats a diagnostic into a hover tooltip showing severity, rule code,
/// source tool, and full message.
pub fn format_diagnostic_tooltip(diag: &Diagnostic, stale: bool) -> String {
    let sev = match diag.severity {
        Severity::Error => "Error",
        Severity::Warning => "Warning",
        Severity::Info => "Info",
    };
    let source = diag.source.label();
    let stale_tag = if stale { " [stale]" } else { "" };
    match diag.code.as_deref() {
        Some(code) if !code.is_empty() => {
            format!("{sev} [{code}] ({source}{stale_tag}): {}", diag.message)
        }
        _ => format!("{sev} ({source}{stale_tag}): {}", diag.message),
    }
}

/// What a line says about its problems: the worst one that starts in it.
#[derive(Debug, PartialEq, Eq)]
struct InlineProblem<'a> {
    severity: Severity,
    stale: bool,
    /// The first line of its message.
    message: &'a str,
    /// The other problems of the line.
    more: usize,
}

fn inline_problem<'a>(diags: &[(&'a Diagnostic, bool)], line: u32) -> Option<InlineProblem<'a>> {
    let mut worst: Option<InlineProblem<'a>> = None;
    for &(diag, stale) in diags.iter().filter(|(d, _)| d.start_line == line) {
        let more = worst.as_ref().map_or(0, |w| w.more + 1);
        match &mut worst {
            Some(w) if w.severity <= diag.severity => w.more = more,
            _ => {
                worst = Some(InlineProblem {
                    severity: diag.severity,
                    stale,
                    message: diag.message.lines().next().unwrap_or_default().trim(),
                    more,
                });
            }
        }
    }
    worst.filter(|w| !w.message.is_empty())
}

fn severity_color(tokens: &ResolvedUiTokens, severity: Severity) -> Rgb {
    match severity {
        Severity::Error => tokens.error,
        Severity::Warning => tokens.warning,
        Severity::Info => tokens.accent,
    }
}

/// Draws a segmented wavy underline from `x0` to `x0 + w` at vertical baseline `uy`
/// using the existing rect pipeline (no extra shaders).
fn draw_wavy_underline(p: &mut Painter, x0: f32, uy: f32, w: f32, color: [f32; 4], clip: Rect) {
    let seg_w = p.s(3.0).round().max(2.0);
    let seg_h = p.s(1.5).round().max(1.0);
    let amp = p.s(1.0).round().max(1.0);
    let mut x = x0;
    let end = x0 + w;
    let mut step = 0usize;
    while x < end {
        let sw = (end - x).min(seg_w);
        let y_off = if step.is_multiple_of(2) { 0.0 } else { -amp };
        p.rect(Rect::new(x, uy + y_off, sw, seg_h), color, None, 0.0, clip);
        x += seg_w;
        step += 1;
    }
}

/// The painted text of `line` in display columns `[first, first + count)`
/// (tabs expanded to stops of `tab_size`, `…` past [`MAX_PAINTED_CHARS`]), split
/// where the color of `spans` changes.
#[cfg(test)]
pub fn painted_runs_with_tab(
    line: &str,
    spans: &[StyledSpan],
    first: usize,
    count: usize,
    tab_size: usize,
) -> Vec<Run> {
    let mut runs = Vec::new();
    painted_runs_into(line, spans, first, count, tab_size, &[], &mut runs);
    runs
}

/// Populates `runs` (clearing any previous contents) with the painted text of
/// `line` in display columns `[first, first + count)`, tracking the current
/// run's end column in O(1) to avoid O(N²) char counting. Each run starts at
/// the column it is drawn at, after the swatches before `starts`.
pub fn painted_runs_into(
    line: &str,
    spans: &[StyledSpan],
    first: usize,
    count: usize,
    tab_size: usize,
    starts: &[usize],
    runs: &mut Vec<Run>,
) {
    let end = first.saturating_add(count);
    // The ones of the line before are written over: their text has room.
    let mut used = 0;
    // Where the last run ends; `None`: nothing goes after it.
    let mut last_end_col = None;
    let mut push = |cell: Cell, color: SyntaxColor, bold: bool| {
        let col = drawn(starts, cell.col);
        let is_loose = cell.is_loose();
        let after = (!is_loose).then_some(col + cell.width);
        if let Some(last) = runs[..used].last_mut()
            && !is_loose
            && last.color == color
            && last.bold == bold
            && last_end_col == Some(col)
        {
            last.text.push_str(cell.text);
            last_end_col = after;
            return;
        }
        if used == runs.len() {
            runs.push(Run {
                col,
                text: String::with_capacity(16),
                color,
                bold,
            });
        }
        let run = &mut runs[used];
        (run.col, run.color, run.bold) = (col, color, bold);
        run.text.clear();
        run.text.push_str(cell.text);
        used += 1;
        last_end_col = after;
    };
    let mut si = 0usize;
    for cell in cells(line, tab_size) {
        if cell.col >= end {
            break;
        }
        if cell.col >= MAX_PAINTED_CHARS {
            if cell.col >= first {
                let more = Cell {
                    text: "…",
                    width: 1,
                    ..cell
                };
                push(more, SyntaxColor::Plain, false);
            }
            break;
        }
        while si < spans.len() && (spans[si].byte_end as usize) <= cell.byte {
            si += 1;
        }
        let (color, bold) = match spans.get(si) {
            Some(s) if (s.byte_start as usize) <= cell.byte => (s.color, s.bold),
            _ => (SyntaxColor::Plain, false),
        };
        if cell.text == "\t" {
            for col in cell.col.max(first)..cell.end().min(end) {
                let space = Cell {
                    text: " ",
                    col,
                    width: 1,
                    ..cell
                };
                push(space, color, bold);
            }
        } else if cell.end() > first {
            // An emoji half out of the window is drawn whole.
            push(cell, color, bold);
        }
    }
    runs.truncate(used);
}

/// Formats `n` in base-10 into a stack buffer without heap allocation.
pub(super) fn format_usize_stack(mut n: usize, buf: &mut [u8; 20]) -> &str {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    // SAFETY: `buf[i..]` contains only ASCII digits `b'0'..=b'9'`.
    unsafe { std::str::from_utf8_unchecked(&buf[i..]) }
}

/// The theme color of `color` (`Plain`: the foreground).
pub fn resolve_color(syntax: &ResolvedSyntax, color: SyntaxColor, foreground: Rgb) -> Rgb {
    match color {
        SyntaxColor::Comment => syntax.comment,
        SyntaxColor::String => syntax.string,
        SyntaxColor::Number => syntax.number,
        SyntaxColor::Keyword => syntax.keyword,
        SyntaxColor::Function => syntax.function,
        SyntaxColor::Type => syntax.r#type,
        SyntaxColor::Parameter => syntax.parameter,
        SyntaxColor::Tag => syntax.tag,
        SyntaxColor::Property => syntax.property,
        SyntaxColor::Operator => syntax.operator,
        SyntaxColor::Punctuation => syntax.punctuation,
        SyntaxColor::Heading => syntax.heading,
        // Markdown (v1.10.0).
        SyntaxColor::Strong => syntax.r#type,
        SyntaxColor::Emphasis => syntax.parameter,
        SyntaxColor::Strike | SyntaxColor::Quote => syntax.comment,
        SyntaxColor::Code => syntax.string,
        SyntaxColor::Link => syntax.function,
        SyntaxColor::Plain => foreground,
    }
}

/// Hit region of a fold control, unless it is scrolled out.
fn push_fold_hit(hits: &mut Vec<HitRegion>, id: WidgetId, rect: Rect) {
    if rect.w > 0.0 && rect.h > 0.0 {
        hits.push(HitRegion {
            rect,
            id,
            cursor: CursorIcon::Pointer,
            tooltip: None,
            enabled: true,
        });
    }
}

/// Digits of the gutter for `count` lines (at least 3).
pub fn gutter_digits(count: usize) -> usize {
    count.max(1).to_string().len().max(3)
}

pub(crate) fn render_code(
    p: &mut Painter,
    view: &mut FileView,
    params: &ViewerParams,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    body: Rect,
) {
    p.base(body, rgba(params.code.colors.background, 1.0), body);
    render_lines(p, view, params, ui, hits, body, None);
}

/// The new side of a diff, drawn by its editor over what the diff paints:
/// the backgrounds, the numbers and the marks (SPEC 40).
pub(crate) struct DiffFrame {
    /// Where the text goes in the body.
    pub text: Rect,
    /// Being edited: the current line and the selection show.
    pub editing: bool,
    pub caret: bool,
}

/// The lines of `view` in `body`, and all that goes with them.
pub(crate) fn render_lines(
    p: &mut Painter,
    view: &mut FileView,
    params: &ViewerParams,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    body: Rect,
    diff: Option<DiffFrame>,
) {
    let colors = params.code.colors;
    let line_count = view.line_count();
    if line_count == 0 {
        return;
    }
    let t = *p.tokens();
    let tab_size = usize::from(params.tab_size.clamp(1, 8));
    let line_h = view.layout.line_h;
    let char_w = view.layout.char_w;
    let size = match diff {
        Some(_) => params.font_px / p.scale,
        None => params.editor_font_px / p.scale,
    };
    let pad = p.s(SPACE[4]);
    // Extra air between the line numbers and the code (SPEC 22).
    let number_gap = p.s(SPACE[3]);
    let gutter_w = match &diff {
        Some(frame) => frame.text.x - body.x,
        None => (gutter_digits(line_count) as f32 * char_w + pad * 2.0 + number_gap).ceil(),
    };
    let text = Rect::new(
        body.x + gutter_w,
        body.y,
        (body.w - gutter_w).max(0.0),
        body.h,
    );
    view.layout.text = text;
    view.set_swatches(params.color_swatches, tab_size);
    if diff.is_none() {
        let fit = (text.w / char_w).floor() as usize;
        view.set_wrap(
            params
                .word_wrap
                .then_some((fit.saturating_sub(1), tab_size)),
        );
        push_text_hit(hits, body);
        view.scroll_x = view.scroll_x.clamp(0.0, view.max_scroll_x());
    }
    view.sync_hidden();
    let scroll_x = view.scroll_x;

    let top = params.top.max(0.0);
    let first = top.floor() as usize;
    let dy = ((top - first as f32) * line_h).round();
    let rows = (body.h / line_h).ceil() as usize + 1;
    // The line and the stretch of it each row on screen shows.
    let shown: Vec<(usize, usize, usize, Segment)> = (first..(first + rows).min(view.row_count()))
        .filter(|&row| view.rows.as_ref().is_none_or(|map| map.shows(row)))
        .map(|row| {
            let (line, sub) = view.line_at(row);
            (row - first, line, sub, view.segment(line, sub))
        })
        .collect();
    if let (Some((_, first, ..)), Some((_, last, ..))) = (shown.first(), shown.last()) {
        view.sync_swatches(*first..=*last);
    }
    let no_colors = LineColors::default();
    let col0 = (scroll_x / char_w).floor() as usize;
    let cols = (text.w / char_w).ceil() as usize + 2;

    let idle = diff.as_ref().is_some_and(|frame| !frame.editing);
    let matching = (params.bracket_matching && !idle)
        .then(|| view.bracket_pair())
        .flatten()
        .map(|(a, b)| ((a.line, a.byte_col), (b.line, b.byte_col)));
    let (current, selection, cursor) = if let Some(buf) = &view.buffer {
        let sel = buf
            .selection()
            .map(|(a, b)| ((a.line, a.byte_col), (b.line, b.byte_col)));
        let show_caret = view.is_editable()
            && params.focused
            && diff.as_ref().is_none_or(|frame| frame.caret)
            && view.goto.is_none()
            && !view.search.as_ref().is_some_and(|s| s.focused);
        let caret = show_caret.then_some((buf.cursor.line, buf.cursor.byte_col));
        (Some(buf.cursor.line), sel, caret)
    } else {
        let sel = view.selection.filter(|s| !s.is_empty()).map(|s| {
            let (a, b) = s.ordered();
            (
                (a.line as usize, a.byte as usize),
                (b.line as usize, b.byte as usize),
            )
        });
        let cur = view.selection.map(|s| s.head.line as usize);
        (cur, sel, None)
    };

    let (current, selection) = match idle {
        true => (None, None),
        false => (current, selection),
    };

    let muted = rgba(colors.gutter_foreground, 1.0);
    let fg = rgba(colors.gutter_active_foreground, 1.0);
    let sel_color = rgba(colors.selection, 0.9);
    let opacity = crate::ui::design::window_opacity();
    // Over the background of a changed line, which has to show.
    let soft = opacity < 1.0 || diff.is_some();
    let current_line_bg = rgba(colors.current_line, if soft { 0.4 } else { 1.0 });
    let bracket_bg = rgba(colors.bracket_match, 1.0);
    let bracket_border = Some(rgba(colors.indent_guide_active, 1.0));
    let bracket_radius = p.s(2.0);
    let caret_color = rgba(p.theme.cursor, 1.0);
    let beam_w = p.s(2.0).round().max(2.0);
    let gutter = Rect::new(body.x, body.y, gutter_w, body.h);

    let (selection, search_hidden) = match view.hidden_values {
        true => (None, true),
        false => (selection, false),
    };
    let hidden_ref = view.hidden_values.then_some(&view.hidden_lines.1);
    let buf_ref = &view.buffer;
    let doc_ref = &view.doc;
    let highlight = &mut view.highlight;
    let search_ref = view.search.as_ref().filter(|_| !search_hidden);
    let folds = &view.folds;
    let line_colors = &view.swatches.lines;
    let cli_stale = view.cli_diagnostics_stale;
    let diags: Vec<(&Diagnostic, bool)> = view
        .local_diagnostics
        .iter()
        .chain(&view.lsp_diagnostics)
        .map(|d| (d, false))
        .chain(view.cli_diagnostics.iter().map(|d| (d, cli_stale)))
        .collect();
    let max_columns = &mut view.max_columns;
    let mut runs_scratch: Vec<Run> = Vec::new();
    let mut num_buf = [0u8; 20];
    let has_diags = !diags.is_empty();
    // Indentation guides: only for the lines on screen (SPEC 22).
    let indents = params.indent_guides.then(|| {
        let line = move |i: usize| match buf_ref {
            Some(buf) => buf.line(i),
            None => doc_ref.as_ref().map_or("", |d| d.line(i)),
        };
        Indents::new(line, line_count, tab_size)
    });
    let active_guide = indents
        .as_ref()
        .zip(current)
        .and_then(|(indents, line)| indents.active(line));
    let guide_w = 1.0;

    for &(row, i, sub, segment) in &shown {
        let y = body.y + row as f32 * line_h - dy;
        // Display column 0 of the line, as this row draws it.
        let LineColors {
            colors: found,
            starts,
        } = line_colors.get(&i).unwrap_or(&no_colors);
        let origin =
            text.x - scroll_x + (segment.hang as f32 - edge(starts, segment.start) as f32) * char_w;
        // The columns `from..to` of the text, as they are drawn.
        let place = |from: usize, to: usize| {
            let (from, to) = (drawn(starts, from), edge(starts, to));
            (origin + from as f32 * char_w, (to - from) as f32 * char_w)
        };
        // The part of display columns `from..to` this row shows.
        let clip_cols = |from: usize, to: usize| {
            let (from, to) = (from.max(segment.start), to.min(segment.end));
            (from < to).then_some((from, to))
        };
        let line = if let Some(lines) = hidden_ref {
            lines.get(i).map_or("", String::as_str)
        } else if let Some(buf) = buf_ref {
            buf.line(i)
        } else {
            doc_ref.as_ref().map_or("", |d| d.line(i))
        };
        let line_cols = display_columns_tab(line, tab_size).min(MAX_PAINTED_CHARS + 1);
        let drawn_cols = drawn(starts, line_cols);
        if drawn_cols > *max_columns {
            *max_columns = drawn_cols;
        }

        if current == Some(i) && selection.is_none() {
            p.rect(
                Rect::new(body.x, y, body.w, line_h),
                current_line_bg,
                None,
                0.0,
                body,
            );
        }
        // The problems of the line, like Error Lens (v1.10.0): a tint over it
        // and the worst one's message after its text.
        let inline = params
            .inline_diagnostics
            .then(|| inline_problem(&diags, i as u32))
            .flatten();
        if let Some(problem) = &inline {
            let alpha = if problem.stale { 0.04 } else { 0.09 };
            p.rect(
                Rect::new(
                    text.x - number_gap,
                    y,
                    body.right() - text.x + number_gap,
                    line_h,
                ),
                rgba(severity_color(&t, problem.severity), alpha),
                None,
                0.0,
                body,
            );
        }
        if let Some(indents) = &indents {
            for level in 0..indents.level(i) {
                let x = (text.x + (level * tab_size) as f32 * char_w - scroll_x).floor();
                if x < text.x || x >= text.right() {
                    continue;
                }
                let active = active_guide
                    .is_some_and(|g| g.level == level && (g.first..=g.last).contains(&i));
                let color = if active {
                    colors.indent_guide_active
                } else {
                    colors.indent_guide
                };
                p.rect(
                    Rect::new(x, y, guide_w, line_h),
                    rgba(color, 1.0),
                    None,
                    0.0,
                    text,
                );
            }
        }
        if let Some(((sl, sb), (el, eb))) = selection
            && (sl..=el).contains(&i)
        {
            let from = if sl == i {
                column_of_byte_tab(line, sb, tab_size)
            } else {
                0
            };
            let to = if el == i {
                column_of_byte_tab(line, eb, tab_size)
            } else {
                // The newline counts as one column.
                display_columns_tab(line, tab_size) + 1
            };
            if let Some((from, to)) = clip_cols(from, to) {
                let (x0, w) = place(from, to);
                p.rect(Rect::new(x0, y, w, line_h), sel_color, None, 0.0, text);
            }
        }
        if let Some(search) = search_ref {
            let (base, found) = search.on_line(i as u32);
            for (k, &(_, a, b)) in found.iter().enumerate() {
                let from = column_of_byte_tab(line, a as usize, tab_size);
                let to = column_of_byte_tab(line, b as usize, tab_size);
                let Some((from, to)) = clip_cols(from, to.max(from + 1)) else {
                    continue;
                };
                let is_current = search.current == Some(base + k);
                let color = if is_current {
                    rgba(t.accent, 0.55)
                } else {
                    rgba(t.accent_soft, 1.0)
                };
                let (x0, w) = place(from, to);
                p.rect(Rect::new(x0, y, w, line_h), color, None, 0.0, text);
            }
        }
        if let Some((b1, b2)) = matching {
            for (bl, bb) in [b1, b2] {
                if bl == i {
                    let col = column_of_byte_tab(line, bb, tab_size);
                    if clip_cols(col, col + 1).is_none() {
                        continue;
                    }
                    let (bx, _) = place(col, col + 1);
                    p.rect(
                        Rect::new(bx, y, char_w, line_h),
                        bracket_bg,
                        bracket_border,
                        bracket_radius,
                        text,
                    );
                }
            }
        }

        if sub == 0 && diff.is_none() {
            let number = format_usize_stack(i + 1, &mut num_buf);
            let shaped = p.text(number, UiFont::Mono, size, WEIGHT_REGULAR, None);
            let nx = body.x + gutter_w - pad - number_gap - shaped.width;
            let color = if current == Some(i) { fg } else { muted };
            p.emit_centered_y(&shaped, nx, y, line_h, color, gutter);
        }

        let line_u32 = i as u32;
        if sub == 0 && folds.range_at(line_u32).is_some() {
            let id = WidgetId::EditorFold(line_u32);
            let folded = folds.is_folded(line_u32);
            // Right of the number, in the gutter's extra room.
            let slot = Rect::new(
                body.x + gutter_w - pad - number_gap,
                y,
                pad + number_gap,
                line_h,
            );
            let icon = if folded {
                Icon::ChevronRight
            } else {
                Icon::ChevronDown
            };
            let color = if ui.hovered == Some(id) { fg } else { muted };
            let icon_px = (line_h * 0.7).round().min(slot.w);
            p.icon(icon, slot, icon_px, color, gutter);
            push_fold_hit(hits, id, slot.intersect(body));
            if folded && segment.is_last() {
                let x = origin
                    + (drawn(starts, display_columns_tab(line, tab_size)) + 1) as f32 * char_w;
                let pill = Rect::new(x, y + 1.0, char_w * 3.0, (line_h - 2.0).max(1.0));
                if pill.right() > text.x && pill.x < text.right() {
                    let alpha = if ui.hovered == Some(id) { 0.22 } else { 0.12 };
                    p.rect(
                        pill,
                        rgba(colors.foreground, alpha),
                        None,
                        bracket_radius,
                        text,
                    );
                    let dots = p.text("⋯", UiFont::Mono, size, WEIGHT_REGULAR, None);
                    let dx = pill.x + ((pill.w - dots.width) * 0.5).floor();
                    p.emit_centered_y(&dots, dx, y, line_h, rgba(colors.foreground, 0.7), text);
                    push_fold_hit(hits, id, pill.intersect(text));
                }
            }
        }

        if has_diags && sub == 0 {
            let line_u32 = i as u32;
            let mut worst: Option<(Severity, bool)> = None;
            let mut gutter_tips: Vec<String> = Vec::new();
            for &(diag, stale) in &diags {
                if line_u32 < diag.start_line || line_u32 > diag.end_line {
                    continue;
                }
                worst = match worst {
                    None => Some((diag.severity, stale)),
                    Some((prev_sev, prev_stale)) => {
                        if diag.severity < prev_sev {
                            Some((diag.severity, stale))
                        } else if diag.severity == prev_sev {
                            Some((prev_sev, prev_stale && stale))
                        } else {
                            Some((prev_sev, prev_stale))
                        }
                    }
                };
                if gutter_tips.len() < 4 {
                    gutter_tips.push(format_diagnostic_tooltip(diag, stale));
                }
            }
            if let Some((sev, stale)) = worst {
                let rgb = severity_color(&t, sev);
                let alpha = if stale { 0.45 } else { 0.95 };
                let dot = p.s(5.0).round().max(4.0);
                let dot_x = body.x + p.s(4.0);
                let dot_y = y + ((line_h - dot) * 0.5).floor();
                p.rect(
                    Rect::new(dot_x, dot_y, dot, dot),
                    rgba(rgb, alpha),
                    None,
                    dot * 0.5,
                    gutter,
                );
                let g_rect = Rect::new(body.x, y, gutter_w, line_h);
                if g_rect.bottom() > body.y && g_rect.y < body.bottom() {
                    hits.push(HitRegion {
                        rect: Rect::new(
                            g_rect.x,
                            g_rect.y.max(body.y),
                            g_rect.w,
                            (g_rect.bottom().min(body.bottom()) - g_rect.y.max(body.y)).max(0.0),
                        ),
                        id: WidgetId::ViewerText,
                        cursor: CursorIcon::Default,
                        tooltip: Some(gutter_tips.join("\n")),
                        enabled: true,
                    });
                }
            }
        }

        // The colors of a hidden value would tell its length and kind.
        let spans = match hidden_ref {
            Some(_) => &[],
            None => highlight.get(i as u32).unwrap_or(&[]),
        };
        let from = undrawn(starts, col0).max(segment.start);
        let count = cols.min(segment.end.saturating_sub(from));
        painted_runs_into(
            line,
            spans,
            from,
            count,
            tab_size,
            starts,
            &mut runs_scratch,
        );
        for (color, &start) in found.iter().zip(starts) {
            if (segment.start..segment.end).contains(&start) {
                let x = origin + edge(starts, start) as f32 * char_w;
                swatches::paint(p, color.rgba, x, y, char_w, line_h, text);
            }
        }
        for run in &runs_scratch {
            if run.text.trim_end().is_empty() {
                continue;
            }
            let mut shaped = p.text(&run.text, UiFont::Mono, size, WEIGHT_REGULAR, None);
            // A family without a bold face falls back to another font, with
            // other widths: the regular one is drawn twice instead.
            let mut twice = false;
            if run.bold {
                let bold = p.text(&run.text, UiFont::Mono, size, WEIGHT_BOLD, None);
                twice = (bold.width - shaped.width).abs() > 1.0;
                if !twice {
                    shaped = bold;
                }
            }
            let color = rgba(
                resolve_color(&colors.syntax, run.color, colors.foreground),
                1.0,
            );
            let x = origin + run.col as f32 * char_w;
            p.emit_centered_y(&shaped, x, y, line_h, color, text);
            if twice {
                let soft = [color[0], color[1], color[2], color[3] * 0.6];
                p.emit_centered_y(&shaped, x + 1.0, y, line_h, soft, text);
            }
        }

        if let Some(problem) = inline
            && segment.is_last()
        {
            let folded = if folds.is_folded(i as u32) { 5 } else { 0 };
            let x = (origin + (drawn_cols + folded + 3) as f32 * char_w).max(text.x);
            let room = text.right() - x - pad;
            if room > char_w * 6.0 {
                let message = match problem.more {
                    0 => problem.message.to_owned(),
                    more => format!("{} (+{more})", problem.message),
                };
                let shaped = p.text(
                    &message,
                    UiFont::Mono,
                    size * 0.92,
                    WEIGHT_REGULAR,
                    Some(room),
                );
                let alpha = if problem.stale { 0.45 } else { 0.85 };
                let color = rgba(severity_color(&t, problem.severity), alpha);
                p.emit_centered_y(&shaped, x, y, line_h, color, text);
            }
        }

        if has_diags {
            let line_u32 = i as u32;
            let uy = (y + line_h - p.s(2.0)).floor();
            for &(diag, stale) in &diags {
                if line_u32 < diag.start_line || line_u32 > diag.end_line {
                    continue;
                }
                let from = if diag.start_line == line_u32 {
                    char_col_to_display_col(line, diag.start_col as usize, tab_size)
                } else {
                    0
                };
                let to = if diag.end_line == line_u32 {
                    char_col_to_display_col(line, diag.end_col as usize, tab_size).max(from + 1)
                } else {
                    line_cols.max(from + 1)
                };
                let Some((from, to)) = clip_cols(from, to) else {
                    continue;
                };
                let (x0, w) = place(from, to);
                if x0 + w < text.x || x0 > text.right() {
                    continue;
                }
                let rgb = severity_color(&t, diag.severity);
                let alpha = if stale { 0.45 } else { 0.95 };
                draw_wavy_underline(p, x0, uy, w, rgba(rgb, alpha), text);

                let hx0 = x0.max(text.x);
                let hx1 = (x0 + w).min(text.right());
                let hy0 = y.max(text.y);
                let hy1 = (y + line_h).min(text.bottom());
                if hx1 > hx0 && hy1 > hy0 {
                    hits.push(HitRegion {
                        rect: Rect::new(hx0, hy0, hx1 - hx0, hy1 - hy0),
                        id: WidgetId::ViewerText,
                        cursor: CursorIcon::Text,
                        tooltip: Some(format_diagnostic_tooltip(diag, stale)),
                        enabled: true,
                    });
                }
            }
        }

        if let Some((cl, cb)) = cursor
            && cl == i
        {
            let col = column_of_byte_tab(line, cb, tab_size);
            if clip_cols(col, col + 1).is_some() {
                let cx = place(col, col + 1).0.floor();
                p.rect(
                    Rect::new(cx, y + 1.0, beam_w, (line_h - 2.0).max(2.0)),
                    caret_color,
                    None,
                    0.0,
                    text,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::document::TAB_WIDTH;

    fn painted_runs(line: &str, spans: &[StyledSpan], first: usize, count: usize) -> Vec<Run> {
        painted_runs_with_tab(line, spans, first, count, TAB_WIDTH)
    }

    #[test]
    fn the_runs_of_another_line_leave_nothing_behind() {
        let mut runs = Vec::new();
        let long = "a\u{1F600}b\u{1F600}c";
        painted_runs_into(long, &[], 0, 40, 4, &[], &mut runs);
        assert!(runs.len() > 2);
        for line in ["xy", "", long] {
            painted_runs_into(line, &[], 0, 40, 4, &[], &mut runs);
            assert_eq!(runs, painted_runs_with_tab(line, &[], 0, 40, 4), "{line}");
        }
    }

    #[test]
    fn modeled_lines_have_a_margin() {
        assert_eq!(modeled_range(0.0, 30.0, 1000), 0..51);
        assert_eq!(modeled_range(100.5, 30.0, 1000), 80..151);
        assert_eq!(modeled_range(990.0, 30.0, 1000), 970..1000);
        assert_eq!(modeled_range(0.0, 30.0, 0), 0..0);
    }

    #[test]
    fn runs_follow_the_spans_and_tabs() {
        let span = |a, b, color| StyledSpan {
            byte_start: a,
            byte_end: b,
            color,
            bold: false,
        };
        let spans = [
            span(0, 2, SyntaxColor::Keyword),
            span(4, 7, SyntaxColor::String),
        ];
        let runs = painted_runs("fn\tx\"s\" y", &spans, 0, 40);
        let summary: Vec<(usize, &str, SyntaxColor)> = runs
            .iter()
            .map(|r| (r.col, r.text.as_str(), r.color))
            .collect();
        assert_eq!(
            summary,
            vec![
                (0, "fn", SyntaxColor::Keyword),
                (2, "  x", SyntaxColor::Plain),
                (5, "\"s\"", SyntaxColor::String),
                (8, " y", SyntaxColor::Plain),
            ]
        );
        // A window that starts inside the tab.
        let runs = painted_runs("fn\tx", &spans, 3, 10);
        assert_eq!(runs[0].col, 3);
        assert_eq!(runs[0].text, " x");
        // Without spans it is the plain painted slice.
        let plain: String = painted_runs("a\tb", &[], 0, 10)
            .iter()
            .map(|r| r.text.as_str())
            .collect();
        assert_eq!(plain, crate::files::document::painted_slice("a\tb", 0, 10));
        // Custom tab width of 2 expands `\t` to 2 spaces at column 0.
        let tab2: String = painted_runs_with_tab("\tx", &[], 0, 10, 2)
            .iter()
            .map(|r| r.text.as_str())
            .collect();
        assert_eq!(tab2, "  x");
        assert_eq!(column_of_byte_tab("\tx", 1, 2), 2);
        assert_eq!(display_columns_tab("a\tb", 2), 3);
    }

    #[test]
    fn what_follows_an_emoji_starts_at_its_column() {
        let spans = [StyledSpan {
            byte_start: 0,
            byte_end: "\"🎉🎉 ok".len() as u32,
            color: SyntaxColor::String,
            bold: false,
        }];
        let runs = |first| -> Vec<(usize, String)> {
            let runs = painted_runs("\"🎉🎉 ok\", x", &spans, first, 40);
            runs.into_iter().map(|r| (r.col, r.text)).collect()
        };
        let at = |col, text: &str| (col, text.to_owned());
        let all = [
            at(0, "\""),
            at(1, "🎉"),
            at(3, "🎉"),
            at(5, " ok"),
            at(8, "\", x"),
        ];
        assert_eq!(runs(0), all);
        // The window starts in the middle of the second one.
        assert_eq!(runs(4), all[2..]);
    }

    #[test]
    fn gutter_fits_the_last_number() {
        assert_eq!(gutter_digits(0), 3);
        assert_eq!(gutter_digits(99), 3);
        assert_eq!(gutter_digits(10_000), 5);
    }

    #[test]
    fn a_line_shows_its_worst_problem() {
        let diag = |line, severity, message: &str| Diagnostic {
            severity,
            start_line: line,
            start_col: 0,
            end_line: line,
            end_col: 1,
            message: message.to_owned(),
            code: None,
            source: crate::lint::DiagnosticSource::LocalSyntax("json"),
        };
        let all = [
            diag(1, Severity::Warning, "unused"),
            diag(1, Severity::Error, "mismatched types\nexpected u8"),
            diag(1, Severity::Info, "hint"),
            diag(2, Severity::Info, ""),
        ];
        let diags: Vec<(&Diagnostic, bool)> = all.iter().map(|d| (d, false)).collect();
        let problem = inline_problem(&diags, 1).expect("line 1 has problems");
        assert_eq!(problem.severity, Severity::Error);
        assert_eq!(problem.message, "mismatched types");
        assert_eq!(problem.more, 2);
        assert_eq!(inline_problem(&diags, 0), None);
        assert_eq!(inline_problem(&diags, 2), None, "no text to show");
    }

    #[test]
    fn diagnostic_col_and_tooltip_format() {
        assert_eq!(char_col_to_display_col("\tab", 0, 4), 0);
        assert_eq!(char_col_to_display_col("\tab", 1, 4), 4);
        assert_eq!(char_col_to_display_col("\tab", 2, 4), 5);

        let diag = Diagnostic {
            severity: Severity::Error,
            start_line: 0,
            start_col: 1,
            end_line: 0,
            end_col: 4,
            message: "mismatched types".to_string(),
            code: Some("E0308".to_string()),
            source: crate::lint::DiagnosticSource::Cli("cargo".to_string()),
        };
        assert_eq!(
            format_diagnostic_tooltip(&diag, false),
            "Error [E0308] (cargo): mismatched types"
        );
        assert_eq!(
            format_diagnostic_tooltip(&diag, true),
            "Error [E0308] (cargo [stale]): mismatched types"
        );
    }
}
