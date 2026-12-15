//! Floating word-completion popup anchored to the code editor cursor (SPEC 19).
//!
//! Reuses the same popover elevation, radius, row height, and typography tokens
//! as `src/ui/completion_popup.rs`.

use winit::window::CursorIcon;

use crate::files::complete::EditorCompletionPopup;

use super::super::design::{CAPTION, Elevation, MONO, RADIUS_LG, RADIUS_SM, ROW_COMPACT_H, SPACE};
use super::super::layout::{Rect, rgba};
use super::super::state::{HitRegion, UiState, WidgetId};
use super::super::widgets::Painter;
use super::code::column_of_byte_tab;
use super::{FileView, ViewerParams};

/// Maximum number of candidate rows shown at once in the editor popup.
pub const EDITOR_COMPLETION_MAX_VISIBLE: usize = 8;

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
    let anchor_x = text.x + start_col as f32 * char_w - view.scroll_x;
    let row = view.folds.row_of(popup.line);
    let cursor_y = body.y + (row as f32 - params.top.max(0.0)) * line_h;

    let visible_rows = popup.candidates.len().min(EDITOR_COMPLETION_MAX_VISIBLE);
    let row_h = p.s(ROW_COMPACT_H);
    let pad_y = p.s(SPACE[1]);
    let pad_x = p.s(SPACE[3]);
    let popup_h = visible_rows as f32 * row_h + pad_y * 2.0;

    // Size width to fit the widest candidate plus detail and badge, bounded reasonably.
    let max_word_chars = popup
        .candidates
        .iter()
        .map(|c| {
            let detail_len = c
                .detail
                .as_deref()
                .map_or(0, |d| d.chars().count().min(28) + 2);
            c.word.chars().count() + detail_len
        })
        .max()
        .unwrap_or(8);
    let desired_w = (max_word_chars as f32 * char_w + p.s(84.0))
        .clamp(p.s(200.0), p.s(420.0))
        .min((body.w - p.s(SPACE[2]) * 2.0).max(p.s(140.0)));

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
    p.floating_surface(rect, &style, p.s(RADIUS_LG), body);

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
        if selected {
            p.rect(
                row_rect,
                rgba(t.accent_soft, 0.95),
                None,
                p.s(RADIUS_SM),
                rect,
            );
        } else if hovered {
            p.rect(
                row_rect,
                rgba(t.accent_soft, 0.45),
                None,
                p.s(RADIUS_SM),
                rect,
            );
        }

        let badge_text = if cand.is_snippet {
            "[Snip]"
        } else {
            cand.badge
        };
        let tag_shaped = p.styled(badge_text, CAPTION, None);
        let tag_x = row_rect.right() - pad_x - tag_shaped.width;
        let tag_color = match badge_text {
            "[Snip]" | "Fn" | "Mod" => accent,
            "Type" | "Iface" | "Class" | "Kw" => rgba(t.warning, 0.95),
            "Var" | "Prop" | "Field" | "File" => rgba(t.success, 0.95),
            _ => muted,
        };
        p.emit_centered_y(&tag_shaped, tag_x, ry, row_h, tag_color, rect);

        let word_x = row_rect.x + pad_x;
        let avail_w = (tag_x - p.s(SPACE[2]) - word_x).max(0.0);
        if avail_w > p.s(12.0) {
            let clip = Rect::new(word_x, ry, avail_w, row_h);
            let shaped = p.styled(&cand.word, MONO, None);
            p.emit_centered_y(&shaped, word_x, ry, row_h, fg, clip);

            if let Some(ref detail) = cand.detail {
                let single_line = collapse_single_line(detail);
                if !single_line.is_empty() {
                    let detail_x = word_x + shaped.width + p.s(SPACE[2]);
                    let detail_avail = (tag_x - p.s(SPACE[2]) - detail_x).max(0.0);
                    if detail_avail > p.s(24.0) {
                        let detail_clip = Rect::new(detail_x, ry, detail_avail, row_h);
                        let detail_shaped = p.styled(&single_line, CAPTION, None);
                        p.emit_centered_y(&detail_shaped, detail_x, ry, row_h, muted, detail_clip);
                    }
                }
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

    // Compact documentation / full type panel below (or beside) the popup for the selected LSP item.
    let doc_text: Option<String> = popup.candidates.get(popup.selected).and_then(|c| {
        let doc = c
            .documentation
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let multiline_detail = c
            .detail
            .as_deref()
            .map(str::trim)
            .filter(|s| s.contains('\n'));
        match (multiline_detail, doc) {
            (Some(det), Some(d)) => Some(format!("{det}\n\n{d}")),
            (Some(det), None) => Some(det.to_owned()),
            (None, Some(d)) => Some(d.to_owned()),
            (None, None) => None,
        }
    });
    if let Some(ref doc) = doc_text {
        let preview: String = doc.chars().take(240).collect();
        let doc_w = rect
            .w
            .max(p.s(260.0))
            .min((body.w - p.s(SPACE[2]) * 2.0).max(p.s(140.0)));
        let doc_pad = p.s(SPACE[2]);
        let doc_shaped = p.styled(&preview, CAPTION, Some((doc_w - doc_pad * 2.0).max(40.0)));
        let doc_h = (doc_shaped.height + doc_pad * 2.0).min(p.s(96.0));
        let doc_y = if rect.bottom() + p.s(2.0) + doc_h <= body.bottom() {
            rect.bottom() + p.s(2.0)
        } else {
            (rect.y - p.s(2.0) - doc_h).max(body.y)
        };
        let doc_rect = Rect::new(rect.x, doc_y.floor(), doc_w.ceil(), doc_h.ceil());
        p.floating_surface(doc_rect, &style, p.s(RADIUS_LG), body);
        p.emit(
            &doc_shaped,
            doc_rect.x + doc_pad,
            doc_rect.y + doc_pad,
            muted,
            doc_rect,
        );
    }
}

/// Collapses multi-line LSP `detail` signatures into a compact single line so
/// they never overflow into adjacent completion rows.
fn collapse_single_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len().min(96));
    let mut prev_space = true;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
        if out.len() >= 120 {
            break;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Renders the lightweight floating LSP hover tooltip card anchored to
/// `(hover.line, hover.byte_col)` without blocking scroll (SPEC 26).
pub(super) fn render_hover_card(
    p: &mut Painter,
    view: &FileView,
    hover: &crate::lsp::nav::HoverState,
    params: &ViewerParams,
    body: Rect,
) {
    if hover.text.trim().is_empty() || body.w <= 1.0 || body.h <= 1.0 {
        return;
    }
    let tab_size = usize::from(params.tab_size.clamp(1, 8));
    let line_h = view.layout.line_h.max(1.0);
    let char_w = view.layout.char_w.max(1.0);
    let text = view.layout.text;

    let line_str = view.line_str(hover.line);
    let col = column_of_byte_tab(line_str, hover.byte_col, tab_size);
    let anchor_x = text.x + col as f32 * char_w - view.scroll_x;
    let row = view.folds.row_of(hover.line);
    let anchor_y = body.y + (row as f32 - params.top.max(0.0)) * line_h;

    let pad = p.s(SPACE[2]);
    let max_w = p
        .s(460.0)
        .min((body.w - p.s(SPACE[3]) * 2.0).max(p.s(140.0)));
    let shaped = p.styled(&hover.text, CAPTION, Some((max_w - pad * 2.0).max(60.0)));
    let card_w = (shaped.width + pad * 2.0).clamp(p.s(160.0), max_w);
    let card_h = (shaped.height + pad * 2.0).min(p.s(200.0));
    let gap = p.s(3.0);

    let y = if anchor_y - gap - card_h >= body.y {
        anchor_y - gap - card_h
    } else if anchor_y + line_h + gap + card_h <= body.bottom() {
        anchor_y + line_h + gap
    } else {
        (body.bottom() - card_h).max(body.y)
    };
    let x = anchor_x.clamp(
        body.x + p.s(SPACE[1]),
        (body.right() - card_w - p.s(SPACE[1])).max(body.x),
    );
    let rect = Rect::new(x.floor(), y.floor(), card_w.ceil(), card_h.ceil());
    let style = p.design.elevation(Elevation::Floating);
    p.floating_surface(rect, &style, p.s(RADIUS_LG), body);
    p.emit(&shaped, rect.x + pad, rect.y + pad, p.fg(0.95), rect);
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
    let anchor_x = text.x + col as f32 * char_w - view.scroll_x;
    let row = view.folds.row_of(sig.line);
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
    p.floating_surface(rect, &style, p.s(RADIUS_SM), body);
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
    let anchor_x = text.x + col as f32 * char_w - view.scroll_x;
    let row = view.folds.row_of(popup.line);
    let cursor_y = body.y + (row as f32 - params.top.max(0.0)) * line_h;

    let visible = popup.actions.len().min(6);
    let row_h = p.s(ROW_COMPACT_H);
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
    p.floating_surface(rect, &style, p.s(RADIUS_LG), body);

    for (i, action) in popup.actions.iter().take(visible).enumerate() {
        let ry = rect.y + pad_y + i as f32 * row_h;
        let row_rect = Rect::new(
            rect.x + p.s(SPACE[1]),
            ry,
            rect.w - p.s(SPACE[1]) * 2.0,
            row_h,
        );
        if i == popup.selected {
            p.rect(
                row_rect,
                rgba(t.accent_soft, 0.95),
                None,
                p.s(RADIUS_SM),
                rect,
            );
        }
        let shaped = p.styled(&action.title, CAPTION, None);
        p.emit_centered_y(&shaped, row_rect.x + pad_x, ry, row_h, p.fg(1.0), row_rect);
    }
}
