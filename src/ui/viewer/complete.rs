//! Floating word-completion popup anchored to the code editor cursor (SPEC 19).
//!
//! Reuses the same popover elevation, radius, row height, and typography tokens
//! as `src/ui/completion_popup.rs`.

use winit::window::CursorIcon;

use crate::files::complete::EditorCompletionPopup;

use super::super::design::{CAPTION, Elevation, MONO, SPACE, metric_row_compact_h, radius_md};
use super::super::layout::{Rect, rgba};
use super::super::state::{HitRegion, UiState, WidgetId};
use super::super::widgets::{Painter, wrapped};
use super::code::column_of_byte_tab;
use super::{FileView, ViewerParams};

/// Maximum number of candidate rows shown at once in the editor popup.
pub const EDITOR_COMPLETION_MAX_VISIBLE: usize = 8;

/// Width and lines of the preview of a snippet.
const PREVIEW_W: f32 = 300.0;
const PREVIEW_LINES: usize = 12;
const PREVIEW_CHARS: usize = PREVIEW_LINES * 60;

/// Shown while the language server starts (SPEC 40).
const LOADING_TYPES: &str = "Loading types\u{2026}";

/// Renders the floating editor word-completion popup anchored to the cursor.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_completion_popup(
    p: &mut Painter,
    view: &FileView,
    popup: &EditorCompletionPopup,
    params: &ViewerParams,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    body: Rect,
) {
    if popup.candidates.is_empty() || body.w <= 1.0 || body.h <= 1.0 {
        return;
    }

    let t = *p.tokens();
    let tab_size = usize::from(params.tab_size.clamp(1, 8));
    let line_h = view.layout.line_h.max(1.0);
    let char_w = view.layout.char_w.max(1.0);
    let text = view.layout.text;

    // Anchor horizontally at the start of the identifier prefix and vertically at the cursor line.
    let line_str = view.line_str(popup.line);
    let start_col = column_of_byte_tab(line_str, popup.prefix_start_byte, tab_size);
    let (row, drawn_col) = view.place_of(popup.line, start_col);
    let anchor_x = text.x + drawn_col as f32 * char_w - view.scroll_x;
    let cursor_y = body.y + (row as f32 - params.top.max(0.0)) * line_h;

    let visible_rows = popup.candidates.len().min(EDITOR_COMPLETION_MAX_VISIBLE);
    let row_h = p.s(metric_row_compact_h());
    let pad_y = p.s(SPACE[1]);
    let pad_x = p.s(SPACE[3]);
    let shown_rows = visible_rows + usize::from(view.lsp_starting);
    let popup_h = shown_rows as f32 * row_h + pad_y * 2.0;

    // Size width cleanly to the widest candidate name + kind badge.
    let max_word_chars = popup
        .candidates
        .iter()
        .map(|c| c.word.chars().count())
        .max()
        .unwrap_or(8);
    // An auto-import says its module next to the badge.
    let asides: Vec<_> = popup
        .candidates
        .iter()
        .map(|c| {
            c.source
                .as_deref()
                .map(|text| p.styled(text, CAPTION, None))
        })
        .collect();
    let aside_w = asides
        .iter()
        .flatten()
        .map(|shaped| shaped.width)
        .fold(0.0, f32::max);
    let desired_w = (max_word_chars as f32 * char_w + p.s(88.0)).clamp(p.s(180.0), p.s(320.0))
        + if aside_w > 0.0 {
            aside_w.min(p.s(180.0)) + p.s(SPACE[3])
        } else {
            0.0
        };
    let desired_w = desired_w.min((body.w - p.s(SPACE[2]) * 2.0).max(p.s(140.0)));

    let gap = p.s(2.0);
    let y = if cursor_y + line_h + gap + popup_h <= body.bottom() {
        cursor_y + line_h + gap
    } else if cursor_y - gap - popup_h >= body.y {
        cursor_y - gap - popup_h
    } else {
        (body.bottom() - popup_h).max(body.y)
    };
    let x = anchor_x.clamp(
        body.x + p.s(SPACE[1]),
        (body.right() - desired_w - p.s(SPACE[1])).max(body.x),
    );
    let rect = Rect::new(x.floor(), y.floor(), desired_w.ceil(), popup_h.ceil());

    let style = p.design.elevation(Elevation::Floating);
    p.floating_surface(rect, &style, p.s(radius_md()), body);

    // Keep the selected row visible inside the 8-row window.
    let scroll = if popup.selected >= EDITOR_COMPLETION_MAX_VISIBLE {
        popup.selected + 1 - EDITOR_COMPLETION_MAX_VISIBLE
    } else {
        0
    };
    let end = (scroll + visible_rows).min(popup.candidates.len());

    let fg = p.fg(1.0);
    let muted = rgba(t.text_muted, 0.85);
    let accent = rgba(t.accent, 0.95);

    for (vis_idx, idx) in (scroll..end).enumerate() {
        let cand = &popup.candidates[idx];
        let ry = rect.y + pad_y + vis_idx as f32 * row_h;
        let row_rect = Rect::new(
            rect.x + p.s(SPACE[1]),
            ry,
            rect.w - p.s(SPACE[1]) * 2.0,
            row_h,
        );
        let id = WidgetId::EditorCompletionItem(idx as u16);
        let selected = idx == popup.selected;
        let hovered = ui.hovered == Some(id);
        if selected || hovered {
            p.rect(row_rect, rgba(t.fill, 1.0), None, p.s(radius_md()), rect);
        }

        let badge_text = if cand.is_snippet {
            "[Snip]"
        } else {
            cand.badge
        };
        let tag_shaped = p.styled(badge_text, CAPTION, None);
        let tag_x = row_rect.right() - pad_x - tag_shaped.width;
        let tag_color = match badge_text {
            "Var" | "Prop" | "Field" => rgba(t.syntax.property, 0.95),
            "Fn" => rgba(t.syntax.function, 0.95),
            "Type" | "Iface" | "Class" => rgba(t.syntax.r#type, 0.95),
            "Kw" => rgba(t.syntax.keyword, 0.95),
            "[Snip]" | "Mod" | "File" => accent,
            _ => muted,
        };
        p.emit_centered_y(&tag_shaped, tag_x, ry, row_h, tag_color, rect);

        let word_x = row_rect.x + pad_x;
        let avail_w = (tag_x - p.s(SPACE[2]) - word_x).max(0.0);
        if avail_w > p.s(12.0) {
            let clip = Rect::new(word_x, ry, avail_w, row_h);
            let shaped = p.styled(&cand.word, MONO, None);
            p.emit_centered_y(&shaped, word_x, ry, row_h, fg, clip);
            if let Some(aside) = &asides[idx] {
                // Right-aligned, or cut at its end where the name leaves less.
                let from = word_x + shaped.width.min(avail_w) + p.s(SPACE[3]);
                let right = tag_x - p.s(SPACE[3]);
                let x = (right - aside.width).max(from);
                let clip = Rect::new(x, ry, (right - x).max(0.0), row_h);
                p.emit_centered_y(aside, x, ry, row_h, muted, clip);
            }
        }

        hits.push(HitRegion {
            rect: row_rect,
            id,
            cursor: CursorIcon::Pointer,
            tooltip: None,
            enabled: true,
        });
    }

    // What a snippet of xlr8's would write.
    if let Some(cand) = popup.candidates.get(popup.selected)
        && cand.is_snippet
        && cand.entry.is_none()
        && let Some(text) = &cand.documentation
    {
        render_preview(p, text, rect, body);
    }

    if view.lsp_starting {
        let ry = rect.y + pad_y + visible_rows as f32 * row_h;
        let shaped = p.styled(LOADING_TYPES, CAPTION, None);
        let x = rect.x + p.s(SPACE[1]) + pad_x;
        p.emit_centered_y(&shaped, x, ry, row_h, muted, rect);
    }
}

/// Draws `text` in a card beside the popup at `popup`, where there is room.
fn render_preview(p: &mut Painter, text: &str, popup: Rect, body: Rect) {
    let gap = p.s(SPACE[1]);
    let pad = p.s(SPACE[3]);
    let room = |w: f32| w.min(p.s(PREVIEW_W));
    let (right, left) = (
        room(body.right() - popup.right() - gap * 2.0),
        room(popup.x - body.x - gap * 2.0),
    );
    let w = right.max(left).floor();
    if w < p.s(PREVIEW_W) * 0.5 {
        return;
    }
    // Only what can show: a `lorem1000` is long to lay out.
    let shown = text.char_indices().nth(PREVIEW_CHARS);
    let text = shown.map_or(text, |(at, _)| &text[..at]);
    let mut lines = wrapped(p, text, CAPTION, w - pad * 2.0);
    lines.truncate(PREVIEW_LINES);
    let row_h = p.s(17.0);
    let h = lines.len() as f32 * row_h + pad * 2.0;
    let x = if right >= left {
        popup.right() + gap
    } else {
        popup.x - gap - w
    };
    let y = popup.y.min(body.bottom() - h).max(body.y);
    let rect = Rect::new(x.floor(), y.floor(), w, h.ceil());
    let style = p.design.elevation(Elevation::Floating);
    p.floating_surface(rect, &style, p.s(radius_md()), body);
    let color = rgba(p.tokens().text_muted, 0.9);
    for (i, line) in lines.iter().enumerate() {
        let y = rect.y + pad + i as f32 * row_h;
        p.emit_centered_y(line, rect.x + pad, y, row_h, color, rect);
    }
}

/// Says at the cursor that what was asked waits for the language server.
pub(super) fn render_loading_types(
    p: &mut Painter,
    view: &FileView,
    params: &ViewerParams,
    body: Rect,
) {
    let Some(buf) = &view.buffer else {
        return;
    };
    let card = crate::lsp::nav::HoverState {
        line: buf.cursor.line,
        byte_col: buf.cursor.byte_col,
        doc_version: buf.version,
        text: String::new(),
        code_lines: Vec::new(),
        doc_lines: vec![LOADING_TYPES.to_owned()],
        request_id: 0,
    };
    render_hover_card(p, view, &card, params, body);
}

/// Renders the syntax-colored floating LSP hover popover anchored to
/// `(hover.line, hover.byte_col)` without blocking scroll (SPEC 26).
pub(super) fn render_hover_card(
    p: &mut Painter,
    view: &FileView,
    hover: &crate::lsp::nav::HoverState,
    params: &ViewerParams,
    body: Rect,
) {
    if (hover.code_lines.is_empty() && hover.doc_lines.is_empty()) || body.w <= 1.0 || body.h <= 1.0
    {
        return;
    }
    let t = *p.tokens();
    let tab_size = usize::from(params.tab_size.clamp(1, 8));
    let editor_line_h = view.layout.line_h.max(1.0);
    let char_w = view.layout.char_w.max(1.0);
    let text = view.layout.text;

    let line_str = view.line_str(hover.line);
    let col = column_of_byte_tab(line_str, hover.byte_col, tab_size);
    let (row, drawn_col) = view.place_of(hover.line, col);
    let anchor_x = text.x + drawn_col as f32 * char_w - view.scroll_x;
    let anchor_y = body.y + (row as f32 - params.top.max(0.0)) * editor_line_h;

    let pad_x = p.s(SPACE[4]);
    let pad_y = p.s(SPACE[3]);
    let max_w = p
        .s(560.0)
        .min((body.w - p.s(SPACE[3]) * 2.0).max(p.s(180.0)));
    let max_h = p
        .s(360.0)
        .min((body.h - p.s(SPACE[4]) * 2.0).max(p.s(120.0)));
    let inner_max_w = (max_w - pad_x * 2.0).max(p.s(80.0));

    let code_row_h = p.s(20.0);
    let doc_row_h = p.s(17.0);
    let divider_gap = if !hover.code_lines.is_empty() && !hover.doc_lines.is_empty() {
        p.s(SPACE[3])
    } else {
        0.0
    };

    let mut content_w: f32 = 0.0;
    for line in &hover.code_lines {
        let w = p.styled(line, MONO, None).width;
        content_w = content_w.max(w);
    }
    for line in &hover.doc_lines {
        let w = p.styled(line, CAPTION, Some(inner_max_w)).width;
        content_w = content_w.max(w);
    }

    let code_h = hover.code_lines.len() as f32 * code_row_h;
    let doc_h = hover.doc_lines.len() as f32 * doc_row_h;
    let card_w = (content_w + pad_x * 2.0).clamp(p.s(180.0), max_w);
    let card_h = (pad_y * 2.0 + code_h + divider_gap + doc_h).min(max_h);
    let gap = p.s(4.0);

    let y = if anchor_y - gap - card_h >= body.y {
        anchor_y - gap - card_h
    } else if anchor_y + editor_line_h + gap + card_h <= body.bottom() {
        anchor_y + editor_line_h + gap
    } else {
        (body.bottom() - card_h).max(body.y)
    };
    let x = anchor_x.clamp(
        body.x + p.s(SPACE[1]),
        (body.right() - card_w - p.s(SPACE[1])).max(body.x),
    );
    let rect = Rect::new(x.floor(), y.floor(), card_w.ceil(), card_h.ceil());
    let style = p.design.elevation(Elevation::Floating);
    p.floating_surface(rect, &style, p.s(radius_md()), body);

    let inner_clip = Rect::new(
        rect.x + pad_x,
        rect.y + pad_y,
        (rect.w - pad_x * 2.0).max(0.0),
        (rect.h - pad_y * 2.0).max(0.0),
    );
    let fg = p.fg(0.95);
    let mut cur_y = rect.y + pad_y;

    for line in &hover.code_lines {
        if cur_y + code_row_h > rect.bottom() - pad_y + p.s(2.0) {
            break;
        }
        let mut cur_x = rect.x + pad_x;
        for (tok, color) in tokenize_hover_line(line, &t.syntax, fg) {
            let shaped = p.styled(tok, MONO, None);
            p.emit_centered_y(&shaped, cur_x, cur_y, code_row_h, color, inner_clip);
            cur_x += shaped.width;
            if cur_x > inner_clip.right() {
                break;
            }
        }
        cur_y += code_row_h;
    }

    if !hover.doc_lines.is_empty() && cur_y < rect.bottom() - pad_y {
        if !hover.code_lines.is_empty() {
            let div_y = cur_y + divider_gap * 0.5;
            p.rect(
                Rect::new(rect.x + pad_x, div_y, (rect.w - pad_x * 2.0).max(0.0), 1.0),
                rgba(t.border, 0.7),
                None,
                0.0,
                rect,
            );
            cur_y += divider_gap;
        }
        let muted = rgba(t.text_muted, 0.9);
        for line in &hover.doc_lines {
            if cur_y + doc_row_h > rect.bottom() - pad_y + p.s(2.0) {
                break;
            }
            let shaped = p.styled(line, CAPTION, Some(inner_clip.w));
            p.emit_centered_y(&shaped, rect.x + pad_x, cur_y, doc_row_h, muted, inner_clip);
            cur_y += doc_row_h;
        }
    }
}

/// Lightweight syntax tokenizer for LSP hover signatures (TS/JS/Astro/Rust/Python/Go)
/// so hover popovers match the active editor code theme without blocking the UI.
fn tokenize_hover_line<'a>(
    line: &'a str,
    syntax: &crate::config::theme::ResolvedSyntax,
    fg: [f32; 4],
) -> Vec<(&'a str, [f32; 4])> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut out = Vec::with_capacity(16);
    let mut i = 0;
    let mut prev_kw: Option<&str> = None;

    while i < len {
        let b = bytes[i];
        // Whitespace
        if b.is_ascii_whitespace() {
            let start = i;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            out.push((&line[start..i], fg));
            continue;
        }
        // Quoted string literals
        if matches!(b, b'"' | b'\'' | b'`') {
            let quote = b;
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push((&line[start..i], rgba(syntax.string, 0.95)));
            prev_kw = None;
            continue;
        }
        // Numeric literals
        if b.is_ascii_digit() {
            let start = i;
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_')
            {
                i += 1;
            }
            out.push((&line[start..i], rgba(syntax.number, 0.95)));
            prev_kw = None;
            continue;
        }
        // Identifiers / keywords / types
        if b.is_ascii_alphabetic() || b == b'_' || b == b'$' {
            let start = i;
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$')
            {
                i += 1;
            }
            let word = &line[start..i];
            let next_non_ws = bytes[i..]
                .iter()
                .find(|c| !c.is_ascii_whitespace())
                .copied();
            let in_parens_tag = start > 0 && bytes[start - 1] == b'(' && next_non_ws == Some(b')');
            let color = if in_parens_tag
                && matches!(
                    word,
                    "alias" | "method" | "property" | "parameter" | "getter" | "setter"
                ) {
                rgba(syntax.property, 0.95)
            } else if is_hover_keyword(word) {
                prev_kw = Some(word);
                rgba(syntax.keyword, 0.95)
            } else if is_hover_builtin_type(word) {
                prev_kw = None;
                rgba(syntax.r#type, 0.95)
            } else if matches!(prev_kw, Some("function" | "fn" | "def" | "func"))
                || next_non_ws == Some(b'(')
            {
                prev_kw = None;
                rgba(syntax.function, 0.95)
            } else if matches!(
                prev_kw,
                Some(
                    "interface"
                        | "type"
                        | "class"
                        | "enum"
                        | "struct"
                        | "trait"
                        | "const"
                        | "let"
                        | "var"
                        | "import"
                )
            ) || word.chars().next().is_some_and(char::is_uppercase)
            {
                prev_kw = None;
                rgba(syntax.r#type, 0.95)
            } else if matches!(next_non_ws, Some(b':' | b'?')) {
                prev_kw = None;
                rgba(syntax.property, 0.95)
            } else {
                prev_kw = None;
                fg
            };
            out.push((word, color));
            continue;
        }
        // Punctuation / operators (UTF-8 safe advance)
        let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
        let tok = &line[i..i + ch_len];
        let color = if matches!(
            b,
            b'=' | b'|' | b'&' | b'?' | b'!' | b'+' | b'-' | b'*' | b'/'
        ) {
            rgba(syntax.operator, 0.9)
        } else {
            rgba(syntax.punctuation, 0.85)
        };
        out.push((tok, color));
        i += ch_len;
    }
    out
}

fn is_hover_keyword(word: &str) -> bool {
    matches!(
        word,
        "const"
            | "let"
            | "var"
            | "function"
            | "interface"
            | "type"
            | "class"
            | "enum"
            | "import"
            | "export"
            | "from"
            | "readonly"
            | "async"
            | "await"
            | "return"
            | "extends"
            | "implements"
            | "new"
            | "typeof"
            | "keyof"
            | "as"
            | "in"
            | "of"
            | "public"
            | "private"
            | "protected"
            | "static"
            | "abstract"
            | "declare"
            | "namespace"
            | "module"
            | "fn"
            | "pub"
            | "struct"
            | "trait"
            | "impl"
            | "mut"
            | "def"
            | "func"
            | "package"
    )
}

fn is_hover_builtin_type(word: &str) -> bool {
    matches!(
        word,
        "string"
            | "number"
            | "boolean"
            | "void"
            | "null"
            | "undefined"
            | "any"
            | "unknown"
            | "never"
            | "object"
            | "bigint"
            | "symbol"
            | "true"
            | "false"
            | "bool"
            | "str"
            | "usize"
            | "isize"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "f32"
            | "f64"
    )
}

/// Renders the compact LSP signature help strip above the cursor line (SPEC 26).
pub(super) fn render_signature_bar(
    p: &mut Painter,
    view: &FileView,
    sig: &crate::lsp::actions::SignatureState,
    params: &ViewerParams,
    body: Rect,
) {
    if sig.label.trim().is_empty() || body.w <= 1.0 || body.h <= 1.0 {
        return;
    }
    let t = *p.tokens();
    let tab_size = usize::from(params.tab_size.clamp(1, 8));
    let line_h = view.layout.line_h.max(1.0);
    let char_w = view.layout.char_w.max(1.0);
    let text = view.layout.text;

    let line_str = view.line_str(sig.line);
    let col = column_of_byte_tab(line_str, sig.byte_col, tab_size);
    let (row, drawn_col) = view.place_of(sig.line, col);
    let anchor_x = text.x + drawn_col as f32 * char_w - view.scroll_x;
    let cursor_y = body.y + (row as f32 - params.top.max(0.0)) * line_h;

    let pad_x = p.s(SPACE[2]);
    let pad_y = p.s(SPACE[1]);
    let display = match sig.active_param.as_deref() {
        Some(param) if !param.is_empty() => format!("{}   [{}]", sig.label, param),
        _ => sig.label.clone(),
    };
    let max_w = p
        .s(520.0)
        .min((body.w - p.s(SPACE[3]) * 2.0).max(p.s(140.0)));
    let shaped = p.styled(&display, CAPTION, Some((max_w - pad_x * 2.0).max(60.0)));
    let bar_w = (shaped.width + pad_x * 2.0).clamp(p.s(140.0), max_w);
    let bar_h = shaped.height + pad_y * 2.0;
    let y = if cursor_y - p.s(3.0) - bar_h >= body.y {
        cursor_y - p.s(3.0) - bar_h
    } else {
        (cursor_y + line_h + p.s(3.0)).min((body.bottom() - bar_h).max(body.y))
    };
    let x = anchor_x.clamp(
        body.x + p.s(SPACE[1]),
        (body.right() - bar_w - p.s(SPACE[1])).max(body.x),
    );
    let rect = Rect::new(x.floor(), y.floor(), bar_w.ceil(), bar_h.ceil());
    let style = p.design.elevation(Elevation::Floating);
    p.floating_surface(rect, &style, p.s(radius_md()), body);
    p.emit(
        &shaped,
        rect.x + pad_x,
        rect.y + pad_y,
        rgba(t.accent, 0.95),
        rect,
    );
}

/// Renders the on-demand Quick Fix (`Ctrl+.`) action picker anchored to the cursor (SPEC 26).
pub(super) fn render_code_actions_popup(
    p: &mut Painter,
    view: &FileView,
    popup: &crate::lsp::actions::CodeActionPopup,
    params: &ViewerParams,
    body: Rect,
) {
    if popup.actions.is_empty() || body.w <= 1.0 || body.h <= 1.0 {
        return;
    }
    let t = *p.tokens();
    let tab_size = usize::from(params.tab_size.clamp(1, 8));
    let line_h = view.layout.line_h.max(1.0);
    let char_w = view.layout.char_w.max(1.0);
    let text = view.layout.text;

    let line_str = view.line_str(popup.line);
    let col = column_of_byte_tab(line_str, popup.byte_col, tab_size);
    let (row, drawn_col) = view.place_of(popup.line, col);
    let anchor_x = text.x + drawn_col as f32 * char_w - view.scroll_x;
    let cursor_y = body.y + (row as f32 - params.top.max(0.0)) * line_h;

    let visible = popup.actions.len().min(6);
    let row_h = p.s(metric_row_compact_h());
    let pad_y = p.s(SPACE[1]);
    let pad_x = p.s(SPACE[3]);
    let popup_h = visible as f32 * row_h + pad_y * 2.0;
    let desired_w = p
        .s(300.0)
        .min((body.w - p.s(SPACE[3]) * 2.0).max(p.s(160.0)));
    let y = if cursor_y + line_h + p.s(2.0) + popup_h <= body.bottom() {
        cursor_y + line_h + p.s(2.0)
    } else {
        (cursor_y - p.s(2.0) - popup_h).max(body.y)
    };
    let x = anchor_x.clamp(
        body.x + p.s(SPACE[1]),
        (body.right() - desired_w - p.s(SPACE[1])).max(body.x),
    );
    let rect = Rect::new(x.floor(), y.floor(), desired_w.ceil(), popup_h.ceil());
    let style = p.design.elevation(Elevation::Floating);
    p.floating_surface(rect, &style, p.s(radius_md()), body);

    // Keep the selected row visible: a common name has many imports.
    let first = (popup.selected + 1).saturating_sub(visible);
    for (i, action) in popup.actions.iter().enumerate().skip(first).take(visible) {
        let ry = rect.y + pad_y + (i - first) as f32 * row_h;
        let row_rect = Rect::new(
            rect.x + p.s(SPACE[1]),
            ry,
            rect.w - p.s(SPACE[1]) * 2.0,
            row_h,
        );
        if i == popup.selected {
            p.rect(row_rect, rgba(t.fill, 1.0), None, p.s(radius_md()), rect);
        }
        let shaped = p.styled(&action.title, CAPTION, None);
        p.emit_centered_y(&shaped, row_rect.x + pad_x, ry, row_h, p.fg(1.0), row_rect);
    }
}
