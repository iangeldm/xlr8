//! The Search view of the Files tab (SPEC 35): fields, options and results.

use std::time::Instant;

use winit::window::CursorIcon;

use crate::project_search::{
    MAX_MATCHES, ProjectSearch, QueryError, Row, SearchField, SearchStatus,
};
use crate::ui::design::{
    BODY, CAPTION, ICON_SM, LABEL, LABEL_STRONG, SPACE, metric_control_h, metric_row_compact_h,
    radius_md,
};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::text::UiFont;
use crate::ui::widgets::{self, EditView, Painter};

use super::file_icons::file_icon;
use super::panel::group_thousands;

/// What of the view a press or the pointer is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SearchWidget {
    /// Back to the tree.
    Tree,
    /// The tree's button that opens the search.
    Search,
    Field(SearchField),
    MatchCase,
    WholeWord,
    Regex,
    ToggleReplace,
    ToggleFilters,
    Refresh,
    Stop,
    /// A row of the results.
    Row(u32),
    /// The `×` of a row: the match or file leaves the list.
    RowDismiss(u32),
    /// Replaces the match or the file of a row.
    RowReplace(u32),
    ReplaceAll,
    UndoReplace,
}

fn id(widget: SearchWidget) -> WidgetId {
    WidgetId::Search(widget)
}

fn push(
    hits: &mut Vec<HitRegion>,
    id: WidgetId,
    rect: Rect,
    cursor: CursorIcon,
    tip: Option<&str>,
) {
    hits.push(HitRegion {
        id,
        rect,
        cursor,
        tooltip: tip.map(str::to_owned),
        enabled: true,
    });
}

/// The header: the way back to the tree, the title and the view's actions.
/// Returns its bottom.
fn render_header(
    p: &mut Painter,
    search: &ProjectSearch,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    header: Rect,
    clip: Rect,
) -> f32 {
    let size = header.h;
    let icon = p.s(ICON_SM);
    let back = Rect::new(header.x, header.y, size, size);
    let refresh = Rect::new(header.right() - size, header.y, size, size);
    let filters = Rect::new(refresh.x - p.s(SPACE[1]) - size, header.y, size, size);
    for (rect, glyph, widget, on, tip) in [
        (
            back,
            Icon::ArrowLeft,
            SearchWidget::Tree,
            false,
            "Back to files (Esc)",
        ),
        (
            filters,
            Icon::Ellipsis,
            SearchWidget::ToggleFilters,
            search.filters_open,
            "Include and Exclude",
        ),
        (
            refresh,
            Icon::Refresh,
            SearchWidget::Refresh,
            false,
            "Refresh",
        ),
    ] {
        widgets::bar_button(
            p,
            ui,
            hits,
            rect,
            glyph,
            icon,
            id(widget),
            on,
            Some(tip.to_owned()),
            clip,
        );
    }
    let x = back.right() + p.s(SPACE[2]);
    let w = filters.x - x;
    if w > 8.0 {
        let title = p.styled("Search", LABEL_STRONG, Some(w));
        p.emit_centered_y(&title, x, header.y, header.h, p.fg(0.86), clip);
    }
    header.bottom()
}

/// A small toggle inside the search field (`Aa`, `ab`, `.*`).
#[allow(clippy::too_many_arguments)]
fn option_button(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    label: &str,
    on: bool,
    widget: SearchWidget,
    tip: &str,
    clip: Rect,
) {
    let t = *p.tokens();
    let id = id(widget);
    let radius = p.s(radius_md());
    if on {
        p.rect(rect, rgba(t.accent_soft, 1.0), None, radius, clip);
    } else if let Some(tint) = widgets::Interaction::of(ui, id).tint(&t) {
        p.rect(rect, tint, None, radius, clip);
    }
    let shaped = p.styled(label, CAPTION, None);
    let color = widgets::state_color(p, ui.hovered == Some(id), on);
    let x = rect.x + ((rect.w - shaped.width) * 0.5).floor();
    p.emit_centered_y(&shaped, x, rect.y, rect.h, color, clip);
    push(
        hits,
        id,
        rect.intersect(clip),
        CursorIcon::Pointer,
        Some(tip),
    );
}

#[allow(clippy::too_many_arguments)]
fn field(
    p: &mut Painter,
    hits: &mut Vec<HitRegion>,
    search: &ProjectSearch,
    which: SearchField,
    rect: Rect,
    text_w: f32,
    focused: bool,
    error: bool,
    clip: Rect,
) {
    let (edit, placeholder) = match which {
        SearchField::Query => (Some(&search.text), "Search"),
        SearchField::Replace => (search.replace.as_ref(), "Replace"),
        SearchField::Include => (Some(&search.include), "Include (e.g. *.rs, src/ui/)"),
        SearchField::Exclude => (Some(&search.exclude), "Exclude"),
    };
    let Some(edit) = edit else { return };
    let editing = focused && search.field == Some(which);
    widgets::field_box(p, rect, editing, error, clip);
    let view = editing.then(|| EditView {
        text: &edit.text,
        cursor: edit.cursor,
        all_selected: edit.all_selected,
    });
    let inner = Rect::new(rect.x, rect.y, text_w.max(0.0), rect.h);
    widgets::field_text(
        p,
        inner,
        &edit.text,
        view,
        placeholder,
        UiFont::Sans,
        rect.intersect(clip),
    );
    push(
        hits,
        id(SearchWidget::Field(which)),
        rect.intersect(clip),
        CursorIcon::Text,
        None,
    );
}

/// A line of small text; returns its bottom.
fn caption(
    p: &mut Painter,
    text: &str,
    color: [f32; 4],
    x: f32,
    y: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let h = p.s(CAPTION.line()) + p.s(SPACE[2]);
    let shaped = p.styled(text, CAPTION, Some(w.max(8.0)));
    p.emit_centered_y(&shaped, x, y, h, color, clip);
    y + h
}

/// Draws the view in `area`. `focused`: it has the keyboard.
pub(crate) fn render(
    p: &mut Painter,
    search: &mut ProjectSearch,
    ui: &UiState,
    area: Rect,
    focused: bool,
    now: Instant,
    hits: &mut Vec<HitRegion>,
) {
    search.list_rect = Rect::default();
    search.row_h = p.s(metric_row_compact_h());
    if area.h <= 0.0 || area.w <= 0.0 {
        return;
    }
    let t = *p.tokens();
    let muted = rgba(t.text_muted, 1.0);
    let error = rgba(t.error, 1.0);
    let pad = p.s(SPACE[2]);
    let gap = p.s(SPACE[1]);
    let control = p.s(metric_control_h());
    let small = p.s(metric_row_compact_h());
    let x = area.x + pad;
    let w = (area.w - pad * 2.0).max(0.0);
    let header = Rect::new(x, area.y, w, small);
    let mut y = render_header(p, search, ui, hits, header, area) + p.s(SPACE[2]);

    // The search field, with the replace chevron and the options.
    let chevron = Rect::new(x, y, small, control);
    let icon = if search.replace.is_some() {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    widgets::bar_button(
        p,
        ui,
        hits,
        chevron,
        icon,
        p.s(ICON_SM),
        id(SearchWidget::ToggleReplace),
        false,
        Some("Toggle Replace".to_owned()),
        area,
    );
    let field_x = chevron.right() + gap;
    let query_rect = Rect::new(field_x, y, (x + w - field_x).max(0.0), control);
    let option_w = p.s(metric_row_compact_h() * 0.9).floor();
    let options_w = option_w * 3.0 + gap;
    let pattern_error = matches!(search.error, Some(QueryError::Pattern(_)));
    field(
        p,
        hits,
        search,
        SearchField::Query,
        query_rect,
        query_rect.w - options_w,
        focused,
        pattern_error,
        area,
    );
    let options = [
        (
            "Aa",
            search.match_case,
            SearchWidget::MatchCase,
            "Match Case",
        ),
        (
            "ab",
            search.whole_word,
            SearchWidget::WholeWord,
            "Whole Word",
        ),
        (".*", search.regex, SearchWidget::Regex, "Use Regex"),
    ];
    for (i, (label, on, widget, tip)) in options.into_iter().enumerate() {
        let rect = Rect::new(
            query_rect.right() - options_w + option_w * i as f32,
            y + gap,
            option_w,
            (control - gap * 2.0).max(0.0),
        );
        option_button(p, ui, hits, rect, label, on, widget, tip, area);
    }
    y += control + gap;
    if let Some(QueryError::Pattern(text)) = &search.error {
        y = caption(p, text, error, field_x, y, query_rect.w, area);
    }
    if search.replace.is_some() {
        // The field and, at its right, Replace All.
        let label = p.styled("Replace All", LABEL, None);
        let all_w = (label.width + p.s(SPACE[4]) * 2.0).ceil();
        let rect = Rect::new(
            field_x,
            y,
            (x + w - field_x - all_w - gap).max(0.0),
            control,
        );
        field(
            p,
            hits,
            search,
            SearchField::Replace,
            rect,
            rect.w,
            focused,
            false,
            area,
        );
        let all = Rect::new(x + w - all_w, y, all_w, control);
        if search.can_replace_all() {
            widgets::button_in_rect(
                p,
                ui,
                hits,
                all,
                "Replace All",
                widgets::ButtonKind::Secondary,
                id(SearchWidget::ReplaceAll),
                None,
                area,
            );
        } else {
            let at = all.x + p.s(SPACE[4]);
            p.emit_centered_y(&label, at, all.y, all.h, muted, area);
        }
        y += control + gap;
    }

    // Include and Exclude, folded behind the header's `…`.
    if search.filters_open {
        for which in [SearchField::Include, SearchField::Exclude] {
            let rect = Rect::new(field_x, y, (x + w - field_x).max(0.0), control);
            let message = match (&search.error, which) {
                (Some(QueryError::Include(m)), SearchField::Include)
                | (Some(QueryError::Exclude(m)), SearchField::Exclude) => Some(m.clone()),
                _ => None,
            };
            field(
                p,
                hits,
                search,
                which,
                rect,
                rect.w,
                focused,
                message.is_some(),
                area,
            );
            y += control + gap;
            if let Some(message) = message {
                y = caption(p, &message, error, field_x, y, rect.w, area);
            }
        }
    }

    // The root, then the summary with Stop.
    let root = search.root.display().to_string();
    y = caption(p, &root, muted, x + gap, y, w - gap, area);
    let summary = summary(search);
    if !summary.is_empty() {
        let row = Rect::new(x, y, w, small);
        let mut text_x = x + gap;
        if search.status == SearchStatus::Running {
            let size = p.s(ICON_SM);
            let slot = Rect::new(text_x, y, size, small);
            widgets::spinner(p, slot, size * 0.8, muted, area, now);
            text_x += size + gap;
        }
        let mut right = row.right();
        if search.status == SearchStatus::Running {
            let stop = Rect::new(right - small, y, small, small);
            widgets::bar_button(
                p,
                ui,
                hits,
                stop,
                Icon::Stop,
                p.s(ICON_SM),
                id(SearchWidget::Stop),
                false,
                Some("Stop".to_owned()),
                area,
            );
            right = stop.x;
        }
        let shaped = p.styled(&summary, CAPTION, Some((right - text_x).max(8.0)));
        p.emit_centered_y(&shaped, text_x, y, small, muted, area);
        y += small;
    }
    if search.status == SearchStatus::Limited {
        let text = format!("Results limited to {}", group_thousands(MAX_MATCHES));
        y = caption(p, &text, rgba(t.warning, 1.0), x + gap, y, w, area);
    }
    for notice in &search.notices {
        y = caption(p, notice, muted, x + gap, y, w, area);
    }
    if search.undo.is_some() && !search.busy {
        let rect = Rect::new(x + gap, y, w - gap, small);
        widgets::button_in_rect(
            p,
            ui,
            hits,
            rect,
            "Undo Replace",
            widgets::ButtonKind::Secondary,
            id(SearchWidget::UndoReplace),
            None,
            area,
        );
        y += small + gap;
    }
    if search.skipped_large > 0 {
        let n = search.skipped_large;
        let files = if n == 1 { "file" } else { "files" };
        let text = format!("{} {files} over 5 MB skipped", group_thousands(n));
        y = caption(p, &text, muted, x + gap, y, w, area);
    }

    let list = Rect::new(area.x, y, area.w, (area.bottom() - y).max(0.0));
    search.list_rect = list;
    if search.files.is_empty() {
        if matches!(search.status, SearchStatus::Done | SearchStatus::Stopped) {
            let hint = search.searched.as_ref().map_or_else(String::new, |q| {
                let mut active = Vec::new();
                if q.match_case {
                    active.push("Match Case".to_owned());
                }
                if q.whole_word {
                    active.push("Whole Word".to_owned());
                }
                if q.regex {
                    active.push("Use Regex".to_owned());
                }
                if !q.include.trim().is_empty() {
                    active.push(format!("Include {}", q.include.trim()));
                }
                if !q.exclude.trim().is_empty() {
                    active.push(format!("Exclude {}", q.exclude.trim()));
                }
                active.join(", ")
            });
            widgets::panel_empty(p, ui, hits, list, Icon::Search, "No results", &hint, &[]);
        } else if search.status == SearchStatus::Idle && search.error.is_none() {
            widgets::panel_empty(
                p,
                ui,
                hits,
                list,
                Icon::FolderSearch,
                "Search in this project",
                "Type a text above and press Enter.",
                &[],
            );
        }
        return;
    }
    render_rows(p, search, ui, list, focused, hits);
}

/// «N results in M files», or what the search is doing.
fn summary(search: &ProjectSearch) -> String {
    if search.status == SearchStatus::Idle {
        return String::new();
    }
    if search.total == 0 && search.status == SearchStatus::Running {
        return "Searching…".to_owned();
    }
    let results = if search.total == 1 {
        "result"
    } else {
        "results"
    };
    let n = search.files.len();
    let files = if n == 1 { "file" } else { "files" };
    let stopped = if search.status == SearchStatus::Stopped {
        " (stopped)"
    } else {
        ""
    };
    format!(
        "{} {results} in {} {files}{stopped}",
        group_thousands(search.total),
        group_thousands(n)
    )
}

/// The visible rows only: the list may hold ten thousand.
fn render_rows(
    p: &mut Painter,
    search: &mut ProjectSearch,
    ui: &UiState,
    list: Rect,
    focused: bool,
    hits: &mut Vec<HitRegion>,
) {
    let t = *p.tokens();
    let row_h = search.row_h;
    search.max_scroll = (search.rows.len() as f32 * row_h - list.h).max(0.0);
    search.scroll_y = search.scroll_y.clamp(0.0, search.max_scroll);
    let first = (search.scroll_y / row_h).floor() as usize;
    let visible = (list.h / row_h).ceil() as usize + 1;
    let pad = p.s(SPACE[2]);
    let gap = p.s(SPACE[2]);
    let icon_px = p.s(ICON_SM);
    let cursor = (focused && search.field.is_none())
        .then_some(search.selected)
        .flatten();
    let template = search.template();
    let replacing = template.is_some();
    let dismiss_w = if replacing { row_h * 2.0 } else { 0.0 };
    let busy = search.busy || search.status == SearchStatus::Running;
    for i in first..(first + visible).min(search.rows.len()) {
        let rect = Rect::new(
            list.x + pad,
            list.y + i as f32 * row_h - search.scroll_y,
            (list.w - pad * 2.0).max(0.0),
            row_h,
        );
        let clip = rect.intersect(list);
        if clip.is_empty() {
            continue;
        }
        let widget = id(SearchWidget::Row(i as u32));
        let radius = p.s(radius_md());
        if cursor == Some(i) {
            p.rect(rect, rgba(t.accent_soft, 1.0), None, radius, list);
        } else if ui.hovered == Some(widget) {
            let tint = p.hover_fill(1.0);
            p.rect(rect, tint, None, radius, list);
        }
        let x0 = rect.x + p.s(SPACE[2]);
        let right = rect.right() - p.s(SPACE[2]);
        match search.rows[i] {
            Row::File(f) => {
                let file = &search.files[f as usize];
                let chevron = if file.folded {
                    Icon::ChevronRight
                } else {
                    Icon::ChevronDown
                };
                let slot = Rect::new(x0, rect.y, icon_px, rect.h);
                p.icon(chevron, slot, icon_px, rgba(t.text_muted, 1.0), clip);
                let (dir, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
                let mut x = slot.right() + gap;
                p.file_icon(
                    file_icon(name),
                    Rect::new(x, rect.y, icon_px, rect.h),
                    icon_px,
                    1.0,
                    clip,
                );
                x += icon_px + gap;
                let count = p.styled(&group_thousands(file.matches.len()), CAPTION, None);
                let count_x = right - count.width - dismiss_w;
                p.emit_centered_y(
                    &count,
                    count_x,
                    rect.y,
                    rect.h,
                    rgba(t.text_muted, 1.0),
                    clip,
                );
                let room = (count_x - gap - x).max(0.0);
                let shaped = p.styled(name, LABEL, Some(room));
                p.emit_centered_y(&shaped, x, rect.y, rect.h, p.fg(0.9), clip);
                x += shaped.width + gap;
                if !dir.is_empty() && count_x - gap - x > p.s(SPACE[5]) {
                    let shaped = p.styled(dir, CAPTION, Some(count_x - gap - x));
                    p.emit_centered_y(&shaped, x, rect.y, rect.h, rgba(t.text_muted, 1.0), clip);
                }
                push(hits, widget, clip, CursorIcon::Pointer, Some(&file.path));
                row_buttons(p, ui, hits, rect, i, (replacing, busy), list);
            }
            Row::Match(f, m) => {
                let found = &search.files[f as usize].matches[m as usize];
                let number = p.styled(&found.line.to_string(), CAPTION, None);
                let number_x = x0 + icon_px + gap;
                p.emit_centered_y(
                    &number,
                    number_x,
                    rect.y,
                    rect.h,
                    rgba(t.text_muted, 1.0),
                    clip,
                );
                let mut x = number_x + number.width + gap;
                let right = right - dismiss_w;
                let (s, e) = (
                    usize::from(found.highlight.start),
                    usize::from(found.highlight.end),
                );
                let old = found.text.get(s..e).unwrap_or("");
                let new = template.as_ref().map(|t| t.expand(old, &found.groups));
                let mut parts = vec![
                    (
                        flat(found.text.get(..s).unwrap_or("").trim_start()),
                        Part::Plain,
                    ),
                    (
                        flat(old),
                        if new.is_some() {
                            Part::Old
                        } else {
                            Part::Match
                        },
                    ),
                ];
                if let Some(new) = &new {
                    parts.push((flat(new), Part::New));
                }
                parts.push((flat(found.text.get(e..).unwrap_or("")), Part::Plain));
                // The match stays in view: the text before it gives way.
                let before = p.styled(&parts[0].0, BODY, None).width;
                let room = (right - x).max(0.0);
                let shift = (before - room * 0.4).max(0.0);
                let text_clip = clip.intersect(Rect::new(x, rect.y, room, rect.h));
                x -= shift;
                let pad_y = p.s(SPACE[1]);
                for (text, part) in parts {
                    if text.is_empty() || x >= right {
                        continue;
                    }
                    let shaped = p.styled(&text, BODY, None);
                    let back = Rect::new(
                        x,
                        rect.y + pad_y,
                        shaped.width,
                        (rect.h - pad_y * 2.0).max(0.0),
                    );
                    let color = match part {
                        Part::Plain => p.fg(0.86),
                        Part::Match => p.fg(0.95),
                        Part::Old => rgba(t.text_muted, 1.0),
                        Part::New => rgba(t.success, 1.0),
                    };
                    match part {
                        Part::Match => {
                            p.rect(back, rgba(t.warning, 0.28), None, 0.0, text_clip);
                        }
                        Part::Old => {
                            p.rect(back, rgba(t.error, 0.22), None, 0.0, text_clip);
                        }
                        Part::New => {
                            p.rect(back, rgba(t.success, 0.18), None, 0.0, text_clip);
                        }
                        Part::Plain => {}
                    }
                    p.emit_centered_y(&shaped, x, rect.y, rect.h, color, text_clip);
                    if part == Part::Old {
                        let line = p.hairline();
                        let y = rect.y + ((rect.h - line) * 0.5).floor();
                        let strike = Rect::new(x, y, shaped.width, line);
                        p.rect(strike, color, None, 0.0, text_clip);
                    }
                    x += shaped.width;
                }
                push(hits, widget, clip, CursorIcon::Pointer, None);
                row_buttons(p, ui, hits, rect, i, (replacing, busy), list);
            }
        }
    }
}

/// Replace and `×` at the right end of a row of the results, while Replace is
/// open. Replace waits for a search that is still running.
fn row_buttons(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    row: Rect,
    index: usize,
    (replacing, busy): (bool, bool),
    clip: Rect,
) {
    if !replacing {
        return;
    }
    let side = row.h;
    let icon_px = p.s(ICON_SM);
    let dismiss = Rect::new(row.right() - side, row.y, side, row.h);
    let replace = Rect::new(dismiss.x - side, row.y, side, row.h);
    if !busy {
        widgets::bar_button(
            p,
            ui,
            hits,
            replace,
            Icon::Check,
            icon_px,
            id(SearchWidget::RowReplace(index as u32)),
            false,
            Some("Replace".to_owned()),
            clip,
        );
    }
    widgets::bar_button(
        p,
        ui,
        hits,
        dismiss,
        Icon::Close,
        icon_px,
        id(SearchWidget::RowDismiss(index as u32)),
        false,
        Some("Dismiss".to_owned()),
        clip,
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Plain,
    Match,
    /// What Replace takes out, struck through.
    Old,
    /// What it puts there.
    New,
}

/// Tabs and control characters as spaces, to paint a line of code.
fn flat(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}
