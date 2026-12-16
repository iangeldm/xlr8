//! Collapsible, resizable "Problems" tray docked at the bottom of the code editor (SPEC 19).

use winit::window::CursorIcon;

use crate::lint::{Diagnostic, Severity};

use super::super::design::{
    CAPTION, ICON_SM, LABEL, LABEL_STRONG, SPACE, metric_row_compact_h, radius_sm,
};
use super::super::icons::Icon;
use super::super::layout::{Rect, rgba};
use super::super::state::{HitRegion, UiState, WidgetId};
use super::super::widgets::Painter;
use super::{FileView, ViewerAction};

/// Minimum logical height of the Problems tray (px).
pub const PROBLEMS_MIN_HEIGHT: f32 = 96.0;
/// Default logical height of the Problems tray (px).
pub const PROBLEMS_DEFAULT_HEIGHT: f32 = 160.0;
/// Maximum fraction of the editor area height the tray can occupy.
pub const PROBLEMS_MAX_RATIO: f32 = 0.5;

/// Quick filter for the Problems tray.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ProblemsFilter {
    #[default]
    All,
    Errors,
    Warnings,
}

impl ProblemsFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Errors => "Errors",
            Self::Warnings => "Warnings",
        }
    }

    pub fn matches(self, severity: Severity) -> bool {
        match self {
            Self::All => true,
            Self::Errors => severity == Severity::Error,
            Self::Warnings => severity == Severity::Warning,
        }
    }
}

/// A single row displayed in the Problems tray.
#[derive(Debug, Clone)]
pub struct ProblemsRow {
    pub diag: Diagnostic,
    pub stale: bool,
}

/// Returns diagnostics of `view` filtered by `filter`, sorted by severity and position.
pub fn filtered_rows(view: &FileView, filter: ProblemsFilter) -> Vec<ProblemsRow> {
    view.sorted_diagnostics()
        .into_iter()
        .filter(|(d, _)| filter.matches(d.severity))
        .map(|(diag, stale)| ProblemsRow { diag, stale })
        .collect()
}

/// Renders the collapsible Problems tray inside `tray`, returning the clamped
/// `scroll_y` offset.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_problems(
    p: &mut Painter,
    view: &FileView,
    filter: ProblemsFilter,
    scroll_y: f32,
    resizing: bool,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    tray: Rect,
) -> f32 {
    if tray.h <= 1.0 || tray.w <= 1.0 {
        return 0.0;
    }

    let t = *p.tokens();
    let hl = p.hairline();
    p.rect(tray, rgba(t.surface, 1.0), None, 0.0, tray);

    // Top resize handle (4 logical px hit zone, highlighted when hovered/dragging).
    let handle_h = p.s(4.0).max(4.0);
    let handle_rect = Rect::new(tray.x, tray.y, tray.w, handle_h);
    let handle_active = resizing || ui.hovered == Some(WidgetId::ProblemsResize);
    let border_color = if handle_active {
        rgba(t.accent, 0.9)
    } else {
        rgba(t.border, 1.0)
    };
    p.rect(
        Rect::new(
            tray.x,
            tray.y,
            tray.w,
            if handle_active { p.s(2.0).max(2.0) } else { hl },
        ),
        border_color,
        None,
        0.0,
        tray,
    );
    hits.push(HitRegion {
        rect: handle_rect,
        id: WidgetId::ProblemsResize,
        cursor: CursorIcon::NsResize,
        tooltip: None,
        enabled: true,
    });

    // Header bar.
    let header_h = p.s(28.0);
    let header = Rect::new(tray.x, tray.y + hl, tray.w, header_h);
    p.rect(
        Rect::new(header.x, header.bottom() - hl, header.w, hl),
        rgba(t.border, 0.65),
        None,
        0.0,
        header,
    );

    let pad = p.s(SPACE[3]);
    let gap = p.s(SPACE[2]);
    let fg = p.fg(1.0);
    let muted = rgba(t.text_muted, 1.0);

    let (errors, warnings) = view.diagnostic_counts();
    let total = view.local_diagnostics.len() + view.cli_diagnostics.len();
    let title_text = format!("Problems ({total})");
    let title_shaped = p.styled(&title_text, LABEL_STRONG, None);
    let mut x = header.x + pad;
    p.emit_centered_y(&title_shaped, x, header.y, header.h, fg, header);
    x += title_shaped.width + p.s(SPACE[4]);

    // Filter pills: All / Errors / Warnings.
    let pill_h = p.s(20.0);
    let pill_y = header.y + ((header.h - pill_h) * 0.5).floor();
    let pill_pad_x = p.s(SPACE[2]);
    let right_controls_w = p.s(56.0);
    for (f, count) in [
        (ProblemsFilter::All, total),
        (ProblemsFilter::Errors, errors),
        (ProblemsFilter::Warnings, warnings),
    ] {
        let label = format!("{} {count}", f.label());
        let shaped = p.styled(&label, CAPTION, None);
        let pill_w = shaped.width + pill_pad_x * 2.0;
        if x + pill_w > header.right() - right_controls_w {
            break;
        }
        let rect = Rect::new(x, pill_y, pill_w, pill_h);
        let id = WidgetId::ProblemsFilter(f);
        let active = filter == f;
        let hovered = ui.hovered == Some(id);
        if active {
            p.rect(
                rect,
                rgba(t.accent_soft, 0.9),
                None,
                p.s(radius_sm()),
                header,
            );
        } else if hovered {
            p.rect(
                rect,
                rgba(t.accent_soft, 0.45),
                None,
                p.s(radius_sm()),
                header,
            );
        }
        let color = if active { fg } else { muted };
        p.emit_centered_y(&shaped, rect.x + pill_pad_x, rect.y, rect.h, color, header);
        hits.push(HitRegion {
            rect,
            id,
            cursor: CursorIcon::Pointer,
            tooltip: None,
            enabled: true,
        });
        x += pill_w + gap;
    }

    // Right controls: Refresh linter & Close.
    let btn_sz = p.s(22.0);
    let btn_y = header.y + ((header.h - btn_sz) * 0.5).floor();
    let icon_px = p.s(ICON_SM);

    let close_rect = Rect::new(header.right() - pad - btn_sz, btn_y, btn_sz, btn_sz);
    let close_id = WidgetId::ViewerAction(ViewerAction::ToggleProblems);
    if ui.hovered == Some(close_id) {
        p.rect(
            close_rect,
            rgba(t.accent_soft, 0.7),
            None,
            p.s(radius_sm()),
            header,
        );
    }
    p.icon(Icon::Close, close_rect, icon_px, muted, header);
    hits.push(HitRegion {
        rect: close_rect,
        id: close_id,
        cursor: CursorIcon::Pointer,
        tooltip: Some("Close Problems".to_string()),
        enabled: true,
    });

    let refresh_rect = Rect::new(close_rect.x - gap - btn_sz, btn_y, btn_sz, btn_sz);
    let refresh_id = WidgetId::ViewerAction(ViewerAction::RunLinter);
    if ui.hovered == Some(refresh_id) {
        p.rect(
            refresh_rect,
            rgba(t.accent_soft, 0.7),
            None,
            p.s(radius_sm()),
            header,
        );
    }
    p.icon(Icon::RotateCw, refresh_rect, icon_px, muted, header);
    hits.push(HitRegion {
        rect: refresh_rect,
        id: refresh_id,
        cursor: CursorIcon::Pointer,
        tooltip: Some("Run Linter".to_string()),
        enabled: true,
    });

    // Virtualized diagnostic rows list.
    let list = Rect::new(
        tray.x,
        header.bottom(),
        tray.w,
        (tray.bottom() - header.bottom()).max(0.0),
    );
    if list.h <= 1.0 {
        return 0.0;
    }

    let rows = filtered_rows(view, filter);
    if rows.is_empty() {
        let empty_msg = match filter {
            ProblemsFilter::All => "No problems detected in this file.",
            ProblemsFilter::Errors => "No errors in this file.",
            ProblemsFilter::Warnings => "No warnings in this file.",
        };
        let shaped = p.styled(empty_msg, CAPTION, None);
        let ex = list.x + pad;
        let ey = list.y + p.s(SPACE[3]);
        p.emit(&shaped, ex, ey, muted, list);
        return 0.0;
    }

    let row_h = p.s(metric_row_compact_h());
    let content_h = rows.len() as f32 * row_h;
    let max_scroll = (content_h - list.h).max(0.0);
    let scroll = scroll_y.clamp(0.0, max_scroll);
    let first = (scroll / row_h).floor().max(0.0) as usize;
    let visible = (list.h / row_h).ceil() as usize + 1;
    let last = (first + visible).min(rows.len());

    for (idx, item) in rows.iter().enumerate().take(last).skip(first) {
        let ry = list.y + idx as f32 * row_h - scroll;
        let row_rect = Rect::new(list.x, ry, list.w, row_h);
        let id = WidgetId::ProblemsRow(idx as u32);
        if ui.hovered == Some(id) {
            p.rect(row_rect, rgba(t.accent_soft, 0.55), None, 0.0, list);
        }

        let (sev_glyph, sev_rgb) = match item.diag.severity {
            Severity::Error => ("\u{2715}", t.error),
            Severity::Warning => ("\u{26a0}", t.warning),
            Severity::Info => ("\u{2139}", t.accent),
        };
        let alpha = if item.stale { 0.5 } else { 1.0 };

        // Right-aligned Ln:Col.
        let loc_text = format!("{}:{}", item.diag.start_line + 1, item.diag.start_col + 1);
        let loc_shaped = p.styled(&loc_text, CAPTION, None);
        let loc_x = row_rect.right() - pad - loc_shaped.width;
        p.emit_centered_y(&loc_shaped, loc_x, ry, row_h, muted, list);

        // Source + optional rule code just to the left of Ln:Col.
        let meta_text = match item.diag.code.as_deref() {
            Some(code) if !code.is_empty() => format!("{} [{}]", item.diag.source.label(), code),
            _ => item.diag.source.label().to_string(),
        };
        let meta_shaped = p.styled(&meta_text, CAPTION, None);
        let meta_x = loc_x - p.s(SPACE[3]) - meta_shaped.width;
        let msg_limit = if meta_x > row_rect.x + p.s(120.0) {
            p.emit_centered_y(&meta_shaped, meta_x, ry, row_h, muted, list);
            meta_x - p.s(SPACE[3])
        } else {
            loc_x - p.s(SPACE[2])
        };

        // Severity glyph + message.
        let sev_shaped = p.styled(sev_glyph, LABEL, None);
        let sx = row_rect.x + pad;
        p.emit_centered_y(&sev_shaped, sx, ry, row_h, rgba(sev_rgb, alpha), list);

        let mx = sx + sev_shaped.width + p.s(SPACE[2]);
        let avail_w = (msg_limit - mx).max(0.0);
        if avail_w > p.s(20.0) {
            let msg_clip = Rect::new(mx, list.y, avail_w, list.h);
            let msg_shaped = p.styled(&item.diag.message, LABEL, None);
            p.emit_centered_y(
                &msg_shaped,
                mx,
                ry,
                row_h,
                if item.stale { muted } else { fg },
                msg_clip,
            );
        }

        let hit_top = ry.max(list.y);
        let hit_bottom = (ry + row_h).min(list.bottom());
        if hit_bottom > hit_top {
            hits.push(HitRegion {
                rect: Rect::new(row_rect.x, hit_top, row_rect.w, hit_bottom - hit_top),
                id,
                cursor: CursorIcon::Pointer,
                tooltip: None,
                enabled: true,
            });
        }
    }

    scroll
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lint::DiagnosticSource;
    use std::path::PathBuf;

    fn diag(severity: Severity, line: u32, col: u32, msg: &str) -> Diagnostic {
        Diagnostic {
            severity,
            start_line: line,
            start_col: col,
            end_line: line,
            end_col: col + 1,
            message: msg.to_string(),
            code: None,
            source: DiagnosticSource::LocalSyntax("json"),
        }
    }

    #[test]
    fn filtered_rows_orders_by_severity_and_filters() {
        let mut view = FileView::new(PathBuf::from("a.json"), "a.json".into(), 1);
        view.local_diagnostics
            .push(diag(Severity::Warning, 5, 0, "warn"));
        view.cli_diagnostics
            .push(diag(Severity::Error, 10, 2, "err"));
        view.cli_diagnostics
            .push(diag(Severity::Info, 1, 0, "info"));

        let all = filtered_rows(&view, ProblemsFilter::All);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].diag.severity, Severity::Error);
        assert_eq!(all[1].diag.severity, Severity::Warning);
        assert_eq!(all[2].diag.severity, Severity::Info);

        let errs = filtered_rows(&view, ProblemsFilter::Errors);
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].diag.message, "err");

        let warns = filtered_rows(&view, ProblemsFilter::Warnings);
        assert_eq!(warns.len(), 1);
        assert_eq!(warns[0].diag.message, "warn");
    }
}
