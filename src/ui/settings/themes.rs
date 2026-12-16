//! `Themes` page of the settings screen (SPEC 10): a gallery with one card
//! per bundled and user theme, drawn with primitives (no screenshots).
//! A click applies the theme; user themes can be renamed and deleted, any
//! theme duplicated. Files are read and written by `settings-worker` only.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;
use winit::window::CursorIcon;

use crate::config::DEFAULT_THEME;
use crate::config::code_theme::{CodeTheme, CodeThemeSource, DEFAULT_CODE_THEME};
use crate::config::patch::{ConfigPatch, parse_path};
use crate::config::theme::{Rgb, Theme, theme_file, unique_name};
#[allow(unused_imports)]
use crate::ui::design::*;
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::text::UiFont;

use super::controls::{self, LineEdit};
use super::{
    ConfirmTarget, Outcome, PageContext, Painter, SettingsAction, SettingsState, ThemeCard,
};

/// Card actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThemeAction {
    /// User themes: open the editor.
    Edit,
    /// Save a copy anywhere (all keys).
    Export,
    Duplicate,
    Rename,
    /// User themes: two-step delete.
    Delete,
}

/// Height of a code theme card and of the code sample inside it.
const CODE_CARD_H: f32 = 156.0;
const CODE_PREVIEW_H: f32 = 96.0;

/// File operations the gallery asks `settings-worker` for.
#[derive(Debug, Clone, PartialEq)]
pub enum ThemeFileOp {
    Write { file: PathBuf, theme: Box<Theme> },
    Rename { from: PathBuf, theme: Box<Theme> },
    Delete(PathBuf),
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Name of the active theme.
fn active(values: &Value) -> &str {
    values
        .get("theme")
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_THEME)
}

fn names(cards: &[ThemeCard]) -> Vec<String> {
    cards.iter().map(|c| c.theme.name.clone()).collect()
}

fn files(cards: &[ThemeCard]) -> Vec<PathBuf> {
    cards.iter().filter_map(|c| c.file.clone()).collect()
}

fn patch_theme(state: &mut SettingsState, name: &str, out: &mut Outcome) {
    state.emit_patch(
        ConfigPatch::for_value(parse_path("theme"), Value::from(name)),
        out,
    );
}

/// Click on a card: apply its theme.
pub fn apply(state: &mut SettingsState, i: usize, out: &mut Outcome) {
    let Some(name) = state
        .themes
        .as_ref()
        .and_then(|c| c.get(i))
        .map(|c| c.theme.name.clone())
    else {
        return;
    };
    if !same(active(&state.values), &name) {
        patch_theme(state, &name, out);
    }
}

/// The cards of the «Code theme» section: `xlr8`, then the loaded themes.
fn code_cards(state: &SettingsState) -> Vec<CodeTheme> {
    let loaded = state.code_themes.as_deref().unwrap_or_default();
    std::iter::once(CodeTheme::follow_app())
        .chain(loaded.iter().cloned())
        .collect()
}

/// Name of the chosen code theme.
fn active_code_theme(values: &Value) -> &str {
    values
        .pointer("/code_editor/theme")
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_CODE_THEME)
}

/// Click on a code theme card: choose it.
pub fn apply_code_theme(state: &mut SettingsState, i: usize, out: &mut Outcome) {
    let Some(card) = code_cards(state).into_iter().nth(i) else {
        return;
    };
    if !same(active_code_theme(&state.values), &card.name) {
        state.emit_patch(
            ConfigPatch::for_value(parse_path("code_editor.theme"), Value::from(card.name)),
            out,
        );
    }
}

/// A card action.
pub fn press_action(
    state: &mut SettingsState,
    i: usize,
    action: ThemeAction,
    ctx: &PageContext,
    out: &mut Outcome,
) {
    let Some(cards) = state.themes.as_ref() else {
        return;
    };
    let Some(card) = cards.get(i).cloned() else {
        return;
    };
    out.redraw = true;
    match action {
        ThemeAction::Duplicate => {
            let Some(dir) = ctx.themes_dir.as_deref() else {
                return;
            };
            let mut theme = (*card.theme).clone();
            theme.name = unique_name(&format!("{} copy", card.theme.name), &names(cards));
            let file = theme_file(dir, &theme.name, &files(cards), None);
            let new_card = ThemeCard {
                theme: Arc::new(theme.clone()),
                bundled: false,
                file: Some(file.clone()),
            };
            if let Some(cards) = &mut state.themes {
                cards.insert(i + 1, new_card);
            }
            out.actions
                .push(SettingsAction::ThemeFile(ThemeFileOp::Write {
                    file,
                    theme: Box::new(theme),
                }));
            // The copy opens in the editor.
            super::theme_editor::open(state, i + 1);
        }
        ThemeAction::Edit if !card.bundled => super::theme_editor::open(state, i),
        ThemeAction::Export => out.actions.push(SettingsAction::Dialog(
            super::transfer::DialogKind::ExportTheme(Box::new((*card.theme).clone())),
        )),
        ThemeAction::Rename if !card.bundled => {
            let id = WidgetId::ThemeCardAction(i, ThemeAction::Rename);
            state.edit = Some((id, LineEdit::new(card.theme.name.clone())));
            state.edit_error = false;
        }
        ThemeAction::Delete if !card.bundled => {
            let target = ConfirmTarget::DeleteTheme(i as u16);
            if state.confirm != Some(target) {
                state.confirm = Some(target);
                return;
            }
            state.confirm = None;
            let Some(file) = card.file.clone() else {
                return;
            };
            if same(active(&state.values), &card.theme.name) {
                state.emit_patch(
                    ConfigPatch::Remove {
                        path: parse_path("theme"),
                    },
                    out,
                );
            }
            if let Some(cards) = &mut state.themes {
                cards.remove(i);
            }
            out.actions
                .push(SettingsAction::ThemeFile(ThemeFileOp::Delete(file)));
        }
        _ => {}
    }
}

/// Commits a rename. An empty or taken name keeps the edit open in error.
pub fn commit_rename(
    state: &mut SettingsState,
    i: usize,
    edit: LineEdit,
    out: &mut Outcome,
) -> bool {
    out.redraw = true;
    let Some(cards) = state.themes.as_ref() else {
        return true;
    };
    let Some(card) = cards.get(i).cloned() else {
        return true;
    };
    let new = edit.text.trim().to_owned();
    if new == card.theme.name {
        return true;
    }
    let taken = cards
        .iter()
        .enumerate()
        .any(|(j, c)| j != i && same(&c.theme.name, &new));
    let Some(from) = card.file.clone() else {
        return true;
    };
    if new.is_empty() || taken {
        state.edit = Some((WidgetId::ThemeCardAction(i, ThemeAction::Rename), edit));
        state.edit_error = true;
        return false;
    }
    let mut theme = (*card.theme).clone();
    theme.name = new.clone();
    let was_active = same(active(&state.values), &card.theme.name);
    if let Some(cards) = &mut state.themes {
        cards[i].theme = Arc::new(theme.clone());
    }
    out.actions
        .push(SettingsAction::ThemeFile(ThemeFileOp::Rename {
            from,
            theme: Box::new(theme),
        }));
    if was_active {
        patch_theme(state, &new, out);
    }
    true
}

// ---------------------------------------------------------------------------
// Drawing

/// Small text link (card actions).
#[allow(clippy::too_many_arguments)]
fn link(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    x: f32,
    y: f32,
    label: &str,
    danger: bool,
    id: WidgetId,
    clip: Rect,
) -> f32 {
    let theme = p.theme;
    let t = p.styled(label, LABEL, None);
    let pad = p.s(SPACE[3]);
    let rect = Rect::new(x, y, t.width + pad * 2.0, t.height + p.s(SPACE[3]));
    if ui.hovered == Some(id) || danger {
        let bg = if danger {
            rgba(theme.ui.error, 0.20)
        } else {
            rgba(theme.foreground, 0.08)
        };
        let r = p.s(radius_md());
        p.rect(rect, bg, None, r, clip);
    }
    let color = if danger {
        rgba(theme.ui.error, 1.0)
    } else {
        rgba(theme.ui.accent, 1.0)
    };
    p.emit(&t, rect.x + pad, rect.y + p.s(SPACE[1]), color, clip);
    hits.push(HitRegion {
        id,
        rect,
        cursor: CursorIcon::Pointer,
        tooltip: None,
        enabled: true,
    });
    rect.right() + p.s(SPACE[2])
}

/// Sample session drawn in `t`'s colors: background, prompt, command,
/// colored output, a selection, the cursor and the 16 ANSI swatches.
pub fn draw_preview(p: &mut Painter, t: &Theme, area: Rect, clip: Rect) {
    let clip = area.intersect(clip);
    let r = p.s(radius_md());
    p.rect(area, rgba(t.background, 1.0), None, r, clip);
    let ansi = t.ansi.to_array();
    let pad = p.s(SPACE[4]);
    let size = 11.0;
    let mut y = area.y + p.s(SPACE[3]);
    let lines: [&[(&str, Rgb)]; 3] = [
        &[
            ("~/xlr8 ", ansi[4]),
            ("❯ ", ansi[2]),
            ("cargo test", t.foreground),
        ],
        &[
            ("test result: ", t.foreground),
            ("ok", ansi[2]),
            (". 42 passed", t.foreground),
        ],
        &[
            ("warning", ansi[3]),
            (": unused ", t.foreground),
            ("error", ansi[1]),
        ],
    ];
    for (row, segments) in lines.iter().enumerate() {
        let mut x = area.x + pad;
        let mut line_h = 0.0f32;
        for (text, color) in segments.iter() {
            let shaped = p.text(text, UiFont::Mono, size, 400, None);
            if row == 2 && *text == ": unused " {
                // A selection over this segment.
                p.rect(
                    Rect::new(x, y, shaped.width, shaped.height),
                    rgba(t.selection_background, 1.0),
                    None,
                    0.0,
                    clip,
                );
                let fg = t.selection_foreground.unwrap_or(*color);
                p.emit(&shaped, x, y, rgba(fg, 1.0), clip);
            } else {
                p.emit(&shaped, x, y, rgba(*color, 1.0), clip);
            }
            x += shaped.width;
            line_h = line_h.max(shaped.height);
        }
        if row == 0 {
            let cw = p.s(SPACE[3]);
            p.rect(
                Rect::new(x + p.s(SPACE[1]), y, cw, line_h),
                rgba(t.cursor, 1.0),
                None,
                0.0,
                clip,
            );
        }
        y += line_h + p.s(SPACE[1]);
    }
    // 16 swatches in two rows.
    let sw = ((area.w - pad * 2.0) / 8.0).floor();
    let sh = p.s(SPACE[3]);
    let base = area.bottom() - p.s(SPACE[3]) - sh * 2.0;
    for (i, c) in ansi.iter().enumerate() {
        let (col, row) = (i % 8, i / 8);
        p.rect(
            Rect::new(
                area.x + pad + col as f32 * sw,
                base + row as f32 * sh,
                sw,
                sh,
            ),
            rgba(*c, 1.0),
            None,
            0.0,
            clip,
        );
    }
}

/// A few lines of code in the colors `card` gives under the app theme.
fn draw_code_preview(p: &mut Painter, card: &CodeTheme, area: Rect, clip: Rect) {
    let clip = area.intersect(clip);
    let c = card.resolve(p.theme).colors;
    let s = c.syntax;
    let r = p.s(radius_md());
    p.rect(area, rgba(c.background, 1.0), None, r, clip);
    let lines: [&[(&str, Rgb)]; 4] = [
        &[("// Greet someone", s.comment)],
        &[
            ("fn ", s.keyword),
            ("greet", s.function),
            ("(", s.punctuation),
            ("name", s.parameter),
            (": ", s.punctuation),
            ("&", s.operator),
            ("str", s.r#type),
            (") {", s.punctuation),
        ],
        &[
            ("    println!", s.function),
            ("(", s.punctuation),
            ("\"hi {name}\"", s.string),
            (", ", s.punctuation),
            ("42", s.number),
            (");", s.punctuation),
        ],
        &[("}", s.punctuation)],
    ];
    let pad = p.s(SPACE[4]);
    let size = 11.0;
    let mut y = area.y + p.s(SPACE[3]);
    for (row, segments) in lines.iter().enumerate() {
        let number = p.text(&(row + 1).to_string(), UiFont::Mono, size, 400, None);
        p.emit(
            &number,
            area.x + pad,
            y,
            rgba(c.gutter_foreground, 1.0),
            clip,
        );
        let mut x = area.x + pad + number.width + p.s(SPACE[4]);
        let line_h = number.height;
        for (text, color) in segments.iter() {
            let shaped = p.text(text, UiFont::Mono, size, 400, None);
            p.emit(&shaped, x, y, rgba(*color, 1.0), clip);
            x += shaped.width;
        }
        y += line_h + p.s(SPACE[1]);
    }
}

/// The «Code theme» section under the gallery. Returns the height used.
#[allow(clippy::too_many_arguments)]
fn render_code_themes(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &SettingsState,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let theme = p.theme;
    let mut y = y0;
    let title = p.styled("Code theme", BODY_STRONG, None);
    p.emit(&title, x, y, rgba(theme.foreground, 1.0), clip);
    y += title.height + p.s(SPACE[1]);
    let help = p.styled(
        "Colors of the editor and the diffs, in the variant of the app theme's mode.",
        CAPTION,
        Some(w),
    );
    p.emit(&help, x, y, rgba(theme.ui.text_muted, 1.0), clip);
    y += help.height + p.s(SPACE[3]);
    let open = controls::draw_button(
        p,
        ui,
        hits,
        x,
        y,
        "Open folder",
        Some(crate::ui::icons::Icon::FolderOpen),
        controls::ButtonStyle::Normal,
        WidgetId::SettingsButton(super::SettingsButton::OpenCodeThemesFolder),
        clip,
    );
    y = open.bottom() + p.s(SPACE[5]);

    let gap = p.s(SPACE[5]);
    let card_w = p.s(THEME_CARD_W);
    let card_h = p.s(CODE_CARD_H);
    let cols = (((w + gap) / (card_w + gap)).floor() as usize).max(1);
    let cards = code_cards(state);
    let active_name = active_code_theme(&state.values);
    for (i, card) in cards.iter().enumerate() {
        let (col, row) = (i % cols, i / cols);
        let rect = Rect::new(
            x + col as f32 * (card_w + gap),
            y + row as f32 * (card_h + gap),
            card_w,
            card_h,
        );
        let id = WidgetId::CodeThemeCard(i);
        let is_active = same(active_name, &card.name);
        let edge = if is_active {
            rgba(theme.ui.accent, 1.0)
        } else if ui.hovered == Some(id) {
            rgba(theme.foreground, 0.35)
        } else {
            rgba(theme.ui.border, 1.0)
        };
        let radius = p.s(radius_lg());
        p.rect(
            rect,
            rgba(theme.ui.surface_elevated, 1.0),
            Some(edge),
            radius,
            clip,
        );
        if is_active {
            let inner = Rect::new(rect.x + 1.0, rect.y + 1.0, rect.w - 2.0, rect.h - 2.0);
            p.rect(inner, [0.0; 4], Some(edge), radius, clip);
        }
        hits.push(HitRegion {
            id,
            rect,
            cursor: CursorIcon::Pointer,
            tooltip: None,
            enabled: true,
        });
        let inset = p.s(SPACE[3]);
        let preview = Rect::new(
            rect.x + inset,
            rect.y + inset,
            rect.w - inset * 2.0,
            p.s(CODE_PREVIEW_H),
        );
        draw_code_preview(p, card, preview, clip);
        let mut ty = preview.bottom() + p.s(SPACE[3]);
        let text_x = rect.x + inset;
        let text_w = rect.w - inset * 2.0;
        let name = p.styled(&card.name, BODY_STRONG, Some(text_w));
        p.emit(&name, text_x, ty, rgba(theme.foreground, 1.0), clip);
        ty += name.height;
        let tag = match card.source {
            CodeThemeSource::Default => "Default",
            CodeThemeSource::Builtin => "Built-in",
            CodeThemeSource::User(_) => "User",
        };
        let tag = p.styled(tag, CAPTION, Some(text_w));
        p.emit(&tag, text_x, ty, rgba(theme.ui.text_muted, 1.0), clip);
    }
    y += cards.len().div_ceil(cols) as f32 * (card_h + gap);
    y - y0
}

/// Draws the gallery. Returns the height used.
#[allow(clippy::too_many_arguments)]
pub fn render(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &SettingsState,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let theme = p.theme;
    let mut y = y0;
    for warning in &state.theme_warnings {
        let t = p.styled(&format!("⚠ {warning}"), CAPTION, Some(w));
        p.emit(&t, x, y, rgba(theme.ui.warning, 1.0), clip);
        y += t.height + p.s(SPACE[2]);
    }
    if !state.theme_warnings.is_empty() {
        y += p.s(SPACE[3]);
    }
    let import = controls::draw_button(
        p,
        ui,
        hits,
        x,
        y,
        "Import theme…",
        Some(crate::ui::icons::Icon::Upload),
        controls::ButtonStyle::Normal,
        WidgetId::SettingsButton(super::SettingsButton::ImportTheme),
        clip,
    );
    y = import.bottom() + p.s(SPACE[5]);
    let gap = p.s(SPACE[5]);
    let card_w = p.s(THEME_CARD_W);
    let card_h = p.s(THEME_CARD_H);
    let cols = (((w + gap) / (card_w + gap)).floor() as usize).max(1);
    let active_name = active(&state.values);
    let empty = Vec::new();
    let (cards, placeholders) = match &state.themes {
        Some(cards) => (cards, 0),
        // Same-size empty cards until the worker answers.
        None => (&empty, crate::config::theme::BUNDLED.len()),
    };
    let count = cards.len().max(placeholders);
    for i in 0..count {
        let (col, row) = (i % cols, i / cols);
        let rect = Rect::new(
            x + col as f32 * (card_w + gap),
            y + row as f32 * (card_h + gap),
            card_w,
            card_h,
        );
        let radius = p.s(radius_lg());
        let Some(card) = cards.get(i) else {
            p.rect(
                rect,
                rgba(theme.foreground, 0.04),
                Some(rgba(theme.ui.border, 1.0)),
                radius,
                clip,
            );
            continue;
        };
        let is_active = same(active_name, &card.theme.name);
        let id = WidgetId::ThemeCard(i);
        let edge = if is_active {
            rgba(theme.ui.accent, 1.0)
        } else if ui.hovered == Some(id) {
            rgba(theme.foreground, 0.35)
        } else {
            rgba(theme.ui.border, 1.0)
        };
        p.rect(
            rect,
            rgba(theme.ui.surface_elevated, 1.0),
            Some(edge),
            radius,
            clip,
        );
        if is_active {
            // A thicker accent border.
            let inner = Rect::new(rect.x + 1.0, rect.y + 1.0, rect.w - 2.0, rect.h - 2.0);
            p.rect(inner, [0.0; 4], Some(edge), radius, clip);
        }
        hits.push(HitRegion {
            id,
            rect,
            cursor: CursorIcon::Pointer,
            tooltip: None,
            enabled: true,
        });
        let inset = p.s(SPACE[3]);
        let preview = Rect::new(
            rect.x + inset,
            rect.y + inset,
            rect.w - inset * 2.0,
            p.s(THEME_PREVIEW_H),
        );
        draw_preview(p, &card.theme, preview, clip);

        let mut ty = preview.bottom() + p.s(SPACE[3]);
        let text_x = rect.x + inset;
        let text_w = rect.w - inset * 2.0;
        let rename_id = WidgetId::ThemeCardAction(i, ThemeAction::Rename);
        let rename_edit = state
            .edit
            .as_ref()
            .filter(|(e, _)| *e == rename_id)
            .map(|(_, e)| e);
        if let Some(edit) = rename_edit {
            let fh = p.s(metric_row_compact_h());
            controls::draw_text_field(
                p,
                hits,
                Rect::new(text_x, ty, text_w, fh),
                &card.theme.name,
                Some(edit),
                "",
                state.edit_error,
                rename_id,
                clip,
            );
            ty += fh + p.s(SPACE[1]);
        } else {
            let name = p.styled(&card.theme.name, BODY_STRONG, Some(text_w));
            p.emit(&name, text_x, ty, rgba(theme.foreground, 1.0), clip);
            ty += name.height;
        }
        let tag = if card.bundled { "Built-in" } else { "User" };
        let meta = if card.theme.author.is_empty() {
            tag.to_owned()
        } else {
            format!("{} · {tag}", card.theme.author)
        };
        let meta_t = p.styled(&meta, CAPTION, Some(text_w));
        p.emit(&meta_t, text_x, ty, rgba(theme.ui.text_muted, 1.0), clip);
        ty += meta_t.height + p.s(SPACE[2]);

        let mut lx = text_x - p.s(SPACE[3]);
        lx = link(
            p,
            ui,
            hits,
            lx,
            ty,
            "Duplicate",
            false,
            WidgetId::ThemeCardAction(i, ThemeAction::Duplicate),
            clip,
        );
        lx = link(
            p,
            ui,
            hits,
            lx,
            ty,
            "Export…",
            false,
            WidgetId::ThemeCardAction(i, ThemeAction::Export),
            clip,
        );
        if !card.bundled {
            lx = link(
                p,
                ui,
                hits,
                lx,
                ty,
                "Edit",
                false,
                WidgetId::ThemeCardAction(i, ThemeAction::Edit),
                clip,
            );
            lx = link(p, ui, hits, lx, ty, "Rename", false, rename_id, clip);
            let armed = state.confirm == Some(ConfirmTarget::DeleteTheme(i as u16));
            let label = if armed { "Delete?" } else { "Delete" };
            link(
                p,
                ui,
                hits,
                lx,
                ty,
                label,
                armed,
                WidgetId::ThemeCardAction(i, ThemeAction::Delete),
                clip,
            );
        }
    }
    let rows = count.div_ceil(cols);
    y += rows as f32 * (card_h + gap) + p.s(SPACE[5]);
    y += render_code_themes(p, ui, hits, state, x, y, w, clip);
    y - y0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::config::theme::Variant;
    use crate::ui::settings::fields::SettingsPage;
    use serde_json::json;

    fn card(name: &str, file: Option<&str>) -> ThemeCard {
        let mut theme = Theme::base(Variant::Dark);
        theme.name = name.to_owned();
        ThemeCard {
            theme: Arc::new(theme),
            bundled: file.is_none(),
            file: file.map(PathBuf::from),
        }
    }

    fn state() -> SettingsState {
        let values = serde_json::to_value(Config::default()).unwrap();
        let mut s = SettingsState::new(SettingsPage::Themes, std::time::Instant::now(), values);
        s.themes = Some(vec![
            card("xlr8 Dark", None),
            card("Mine", Some("themes/mine.json")),
        ]);
        s
    }

    fn ctx() -> PageContext {
        PageContext {
            themes_dir: Some(PathBuf::from("themes")),
            ..PageContext::default()
        }
    }

    #[test]
    fn code_theme_cards_start_with_the_default_and_write_the_config_key() {
        let mut s = state();
        s.code_themes = Some(crate::config::code_theme::builtin());
        let names: Vec<_> = code_cards(&s).into_iter().map(|c| c.name).collect();
        assert_eq!(
            names,
            ["xlr8", "One", "GitHub", "Tokyo Night", "Catppuccin"]
        );
        let mut out = Outcome::default();
        apply_code_theme(&mut s, 0, &mut out);
        assert!(out.actions.is_empty(), "already chosen");
        apply_code_theme(&mut s, 1, &mut out);
        assert_eq!(s.values["code_editor"]["theme"], json!("One"));
        assert_eq!(out.actions.len(), 1);
    }

    #[test]
    fn duplicate_creates_a_unique_copy_file() {
        let mut s = state();
        let mut out = Outcome::default();
        press_action(&mut s, 0, ThemeAction::Duplicate, &ctx(), &mut out);
        press_action(&mut s, 0, ThemeAction::Duplicate, &ctx(), &mut out);
        let writes: Vec<(PathBuf, String)> = out
            .actions
            .iter()
            .filter_map(|a| match a {
                SettingsAction::ThemeFile(ThemeFileOp::Write { file, theme }) => {
                    Some((file.clone(), theme.name.clone()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            writes,
            [
                (
                    PathBuf::from("themes/xlr8-dark-copy.json"),
                    "xlr8 Dark copy".to_owned()
                ),
                (
                    PathBuf::from("themes/xlr8-dark-copy-2.json"),
                    "xlr8 Dark copy (2)".to_owned()
                ),
            ]
        );
        assert_eq!(s.themes.as_ref().unwrap().len(), 4);
    }

    #[test]
    fn rename_validates_and_follows_the_active_theme() {
        let mut s = state();
        let mut out = Outcome::default();
        apply(&mut s, 1, &mut out);
        assert_eq!(s.values["theme"], json!("Mine"));
        press_action(&mut s, 1, ThemeAction::Rename, &ctx(), &mut out);
        let mut out = Outcome::default();
        // Taken name: refused.
        assert!(!commit_rename(
            &mut s,
            1,
            LineEdit::new("XLR8 dark"),
            &mut out
        ));
        assert!(s.edit_error);
        let mut out = Outcome::default();
        assert!(commit_rename(&mut s, 1, LineEdit::new("Solar"), &mut out));
        assert!(matches!(
            &out.actions[0],
            SettingsAction::ThemeFile(ThemeFileOp::Rename { from, theme })
                if from == &PathBuf::from("themes/mine.json") && theme.name == "Solar"
        ));
        assert_eq!(s.values["theme"], json!("Solar"));
    }

    #[test]
    fn deleting_the_active_theme_goes_back_to_the_default_first() {
        let mut s = state();
        let mut out = Outcome::default();
        apply(&mut s, 1, &mut out);
        let mut out = Outcome::default();
        press_action(&mut s, 1, ThemeAction::Delete, &ctx(), &mut out);
        assert!(out.actions.is_empty(), "first click only arms");
        press_action(&mut s, 1, ThemeAction::Delete, &ctx(), &mut out);
        assert_eq!(
            out.actions,
            [
                SettingsAction::Patch(ConfigPatch::Remove {
                    path: parse_path("theme")
                }),
                SettingsAction::ThemeFile(ThemeFileOp::Delete(PathBuf::from("themes/mine.json"))),
            ]
        );
        // Bundled themes cannot be deleted or renamed.
        let mut out = Outcome::default();
        press_action(&mut s, 0, ThemeAction::Delete, &ctx(), &mut out);
        press_action(&mut s, 0, ThemeAction::Delete, &ctx(), &mut out);
        assert!(out.actions.is_empty());
    }
}
