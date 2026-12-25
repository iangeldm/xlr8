//! Page bodies of the settings screen (SPEC 10). Field pages are generated
//! from `FIELDS`; pages with their own editors (themes, profiles,
//! keybindings, config.json) are added by later steps.

use crate::extensions::{ExtensionId, ExtensionSet};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::text::UiFont;

use super::controls::{self, ButtonStyle, ControlPart, part};
use super::customize;
use super::fields::{FieldDesc, FieldKind, SettingsPage, fields_of};
use super::font_picker;
use super::interact::{dropdown_label, is_modified, slider_fraction, slider_text, value_at};
use super::json_page;
use super::keybindings;
use super::profiles;
use super::theme_editor;
use super::themes;
use super::transfer;
use super::{ConfirmTarget, PageContext, Painter, SettingsButton, SettingsState};
#[allow(unused_imports)]
use crate::ui::design::*;

/// Draws the body of `state.page` from `area.y` (only `x`, `y` and `w` are
/// used). Returns the height used.
pub fn render_page(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &mut SettingsState,
    ctx: &PageContext,
    area: Rect,
    clip: Rect,
) -> f32 {
    let mut y = area.y;
    if state.page == SettingsPage::Session {
        y += render_session(p, ui, hits, state, area.x, y, area.w, clip);
    } else if state.page == SettingsPage::SourceControl {
        y += render_source_control(p, ui, hits, state, area.x, y, area.w, clip);
    } else if state.page == SettingsPage::Files {
        y += render_files(p, ui, hits, state, ctx, area.x, y, area.w, clip);
    } else if state.page == SettingsPage::Extensions {
        y += render_extensions(p, ui, hits, state, area.x, y, area.w, clip);
    } else if state.page == SettingsPage::Customize {
        y += customize::render(p, ui, hits, state, area.x, y, area.w, clip);
    } else if state.page == SettingsPage::Remote {
        y += super::remote::render(p, ui, hits, state, area.x, y, area.w, clip);
        y += render_fields(p, ui, hits, state, state.page, area.x, y, area.w, clip);
    } else {
        y += render_fields(p, ui, hits, state, state.page, area.x, y, area.w, clip);
    }
    if state.page == SettingsPage::History {
        y += history_buttons(p, ui, hits, state, ctx, area.x, y, clip);
    }
    if state.page == SettingsPage::ConfigJson {
        y += json_page::render(p, ui, hits, state, area.x, y, area.w, clip);
    }
    if state.page == SettingsPage::Advanced {
        y += transfer::render_advanced(p, ui, hits, state, area.x, y, area.w, clip);
    }
    if state.page == SettingsPage::Themes {
        y += if state.theme_editor.is_some() {
            theme_editor::render(p, ui, hits, state, area.x, y, area.w, clip)
        } else {
            themes::render(p, ui, hits, state, area.x, y, area.w, clip)
        };
    }
    if state.page == SettingsPage::Keybindings {
        y += keybindings::render(p, ui, hits, state, area.x, y, area.w, clip);
    }
    #[cfg(feature = "sql")]
    if state.page == SettingsPage::Sql {
        y += super::sql::render(p, ui, hits, state, area.x, y, area.w, clip);
    }
    if state.page == SettingsPage::Ssh {
        y += super::ssh::render(p, ui, hits, state, area.x, y, area.w, clip);
    }
    if state.page == SettingsPage::Profiles {
        y += profiles::render(p, ui, hits, state, ctx, area.x, y, area.w, clip);
    }
    y - area.y
}

/// Rows of every field of `page`. Returns the height used.
#[allow(clippy::too_many_arguments)]
fn render_fields(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &mut SettingsState,
    page: SettingsPage,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let mut y = y0;
    let gap = p.s(SPACE[5]);
    for (i, field) in fields_of(page, state.extensions) {
        if matches!(field.kind, FieldKind::Composite) {
            continue;
        }
        y += render_field(p, ui, hits, state, i as u16, field, x, y, w, clip) + gap;
    }
    y - y0
}

/// Whether any of the fields at `paths` shows with the extensions of `on`.
fn any_shown(paths: &[&str], on: ExtensionSet) -> bool {
    super::fields::FIELDS
        .iter()
        .any(|f| paths.contains(&f.path) && f.shown(on))
}

/// The Session page (SPEC 14): its fields in four sections, with
/// `Clear saved session` under Restore. Returns the height used.
#[allow(clippy::too_many_arguments)]
fn render_session(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &mut SettingsState,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let t = *p.tokens();
    let gap = p.s(SPACE[5]);
    let mut y = y0;
    let sections: [(&str, Icon, &[&str]); 5] = [
        (
            "Restore",
            Icon::History,
            &[
                "session.restore",
                "session.max_lines_per_tab",
                "session.max_save_delay_secs",
            ],
        ),
        (
            "Closing",
            Icon::Close,
            &["session.confirm_close", "session.close_timeout_ms"],
        ),
        (
            "Browser",
            Icon::Globe,
            &[
                "browser.embedded",
                "browser.detect_ports",
                "browser.open_on_detect",
                "browser.reload_on_restart",
                "browser.capture_console",
                "browser.search_url",
            ],
        ),
        (
            "Notifications",
            Icon::Bell,
            &[
                "notifications.enabled",
                "notifications.osc",
                "notifications.long_command_secs",
            ],
        ),
        ("Updates", Icon::Download, &["updates.check"]),
    ];
    for (n, (title, icon, paths)) in sections.into_iter().enumerate() {
        if !any_shown(paths, state.extensions) {
            continue;
        }
        if n > 0 {
            y += p.s(SPACE[4]);
        }
        let heading = p.styled(title, TITLE, Some(w));
        let icon_px = p.s(ICON_MD);
        p.icon(
            icon,
            Rect::new(x, y, icon_px, heading.height),
            icon_px,
            rgba(t.text_muted, 1.0),
            clip,
        );
        p.emit(&heading, x + icon_px + p.s(SPACE[2]), y, p.fg(1.0), clip);
        y += heading.height + p.s(SPACE[4]);
        for (i, field) in fields_of(SettingsPage::Session, state.extensions) {
            if paths.contains(&field.path) {
                y += render_field(p, ui, hits, state, i as u16, field, x, y, w, clip) + gap;
            }
        }
        if title == "Restore" {
            y += clear_session_button(p, ui, hits, state, x, y, w, clip) + gap;
        }
    }
    y - y0
}

/// Settings › Source Control (SPEC 17): the panel's options, then the AI
/// section with the model, the API key block and the AI options. Returns
/// the height used.
#[allow(clippy::too_many_arguments)]
fn render_source_control(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &mut SettingsState,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let t = *p.tokens();
    let gap = p.s(SPACE[5]);
    let mut y = y0;
    let heading = |p: &mut Painter, title: &str, icon: Icon, y: &mut f32| {
        let shaped = p.styled(title, TITLE, Some(w));
        let icon_px = p.s(ICON_MD);
        p.icon(
            icon,
            Rect::new(x, *y, icon_px, shaped.height),
            icon_px,
            rgba(t.text_muted, 1.0),
            clip,
        );
        p.emit(&shaped, x + icon_px + p.s(SPACE[2]), *y, p.fg(1.0), clip);
        *y += shaped.height + p.s(SPACE[4]);
    };
    let field = |p: &mut Painter,
                 hits: &mut Vec<HitRegion>,
                 state: &mut SettingsState,
                 path: &str,
                 y: &mut f32| {
        for (i, f) in fields_of(SettingsPage::SourceControl, state.extensions) {
            if f.path == path {
                *y += render_field(p, ui, hits, state, i as u16, f, x, *y, w, clip) + gap;
            }
        }
    };
    heading(p, "Source Control", Icon::GitBranch, &mut y);
    for path in [
        "source_control.auto_fetch_minutes",
        "source_control.confirm_discard",
        "source_control.smart_commit",
        "source_control.graph_page_size",
    ] {
        field(p, hits, state, path, &mut y);
    }
    if !state.extensions.contains(ExtensionId::AiCommit) {
        return y - y0;
    }
    y += p.s(SPACE[4]);
    heading(p, "AI commit messages (OpenRouter)", Icon::Chart, &mut y);
    field(p, hits, state, "source_control.ai.model", &mut y);
    y += super::ai_page::render_key_block(p, ui, hits, state, x, y, w, clip) + gap;
    for path in [
        "source_control.ai.max_diff_kb",
        "source_control.ai.recent_commits",
        "source_control.ai.system_prompt",
    ] {
        field(p, hits, state, path, &mut y);
    }
    y - y0
}

/// Settings › Files (SPEC 13 + SPEC 18): Code Editor, Files & Diff, and
/// External Editor sections with the detected editors list.
#[allow(clippy::too_many_arguments)]
fn render_files(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &mut SettingsState,
    ctx: &PageContext,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let t = *p.tokens();
    let gap = p.s(SPACE[5]);
    let mut y = y0;
    let sections: [(&str, Icon, &[&str]); 5] = [
        (
            "Code Editor",
            Icon::FileCode,
            &[
                "code_editor.tab_size",
                "code_editor.insert_spaces",
                "code_editor.auto_close_brackets",
                "code_editor.auto_close_tags",
                "code_editor.color_swatches",
                "code_editor.auto_save",
                "code_editor.auto_save_delay_ms",
                "code_editor.trim_trailing_whitespace",
                "code_editor.confirm_trash",
                "code_editor.local_validation",
                "code_editor.lint_on_save",
                "code_editor.format_on_save",
                "code_editor.word_completions",
                "code_editor.snippets.enabled",
            ],
        ),
        (
            "Language Servers (LSP)",
            Icon::FileCode,
            &[
                "code_editor.lsp.enabled",
                "code_editor.lsp.idle_timeout_secs",
                "code_editor.lsp.max_servers",
                "code_editor.lsp.max_file_size_kb",
                "code_editor.lsp.hover",
                "code_editor.lsp.signature_help",
                "code_editor.lsp.suppress_redundant_cli_linters",
            ],
        ),
        (
            "Markdown preview",
            Icon::Eye,
            &["markdown.remote_images", "markdown.mermaid"],
        ),
        (
            "Files & Diff",
            Icon::Folder,
            &[
                "files.show_hidden",
                "files.respect_gitignore",
                "diff.default_view",
            ],
        ),
        (
            "External Editor",
            Icon::ExternalLink,
            &["external_editor.preferred"],
        ),
    ];
    for (n, (title, icon, paths)) in sections.into_iter().enumerate() {
        if !any_shown(paths, state.extensions) {
            continue;
        }
        if n > 0 {
            y += p.s(SPACE[4]);
        }
        let heading = p.styled(title, TITLE, Some(w));
        let icon_px = p.s(ICON_MD);
        p.icon(
            icon,
            Rect::new(x, y, icon_px, heading.height),
            icon_px,
            rgba(t.text_muted, 1.0),
            clip,
        );
        p.emit(&heading, x + icon_px + p.s(SPACE[2]), y, p.fg(1.0), clip);
        y += heading.height + p.s(SPACE[4]);
        for (i, field) in fields_of(SettingsPage::Files, state.extensions) {
            if paths.contains(&field.path) {
                y += render_field(p, ui, hits, state, i as u16, field, x, y, w, clip) + gap;
            }
        }
        if n == 0 {
            y += render_snippets_section(p, ui, hits, state, x, y, w, clip) + gap;
        }
    }
    y += detected_editors(p, ui, hits, ctx, x, y, w, clip);
    y - y0
}

/// Settings › Extensions (SPEC 26): optional LSP type servers & linters that
/// users can install or uninstall manually on demand without bloating the binary.
#[allow(clippy::too_many_arguments)]
fn render_extensions(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &SettingsState,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    use crate::lsp::extensions::{EXTENSIONS, ExtensionStatus};

    let t = *p.tokens();
    let mut y = y0;

    let heading = p.styled("Extensions & Language Tools", TITLE, Some(w));
    p.emit(&heading, x, y, p.fg(1.0), clip);
    y += heading.height + p.s(SPACE[2]);

    let intro = p.styled(
        "xlr8 does not bundle external runtimes or language servers so the app stays lightweight with zero idle overhead. Install any optional LSP type server or linter below into xlr8's data folder—or uninstall it at any time. Restart or reopen your code tab after installing.",
        CAPTION,
        Some(w),
    );
    p.emit(&intro, x, y, rgba(t.text_muted, 1.0), clip);
    y += intro.height + p.s(SPACE[3]);

    let refresh_btn = controls::draw_button(
        p,
        ui,
        hits,
        x,
        y,
        "Refresh status",
        None,
        ButtonStyle::Normal,
        WidgetId::SettingsButton(SettingsButton::RefreshExtensions),
        clip,
    );
    y += refresh_btn.h + p.s(SPACE[4]);

    let card_pad = p.s(SPACE[3]);
    let card_gap = p.s(SPACE[3]);
    for (i, ext) in EXTENSIONS.iter().enumerate() {
        let status = state
            .extension_statuses
            .get(i)
            .copied()
            .unwrap_or(ExtensionStatus::NotInstalled);
        let status_label = match status {
            ExtensionStatus::NotInstalled => "Not installed",
            ExtensionStatus::InstalledManaged => "Installed",
            ExtensionStatus::InstalledExternal => "Installed (PATH)",
            ExtensionStatus::NeedsRepair => "Needs repair: TypeScript without tsserver.js",
            ExtensionStatus::Busy => "Working\u{2026}",
        };
        let status_color = match status {
            ExtensionStatus::InstalledManaged | ExtensionStatus::InstalledExternal => {
                rgba(t.success, 1.0)
            }
            ExtensionStatus::NeedsRepair => rgba(t.warning, 1.0),
            ExtensionStatus::Busy => rgba(t.accent, 1.0),
            ExtensionStatus::NotInstalled => rgba(t.text_muted, 0.9),
        };

        let text_w = (w - card_pad * 2.0 - p.s(120.0)).max(p.s(120.0));
        let title_str = format!("{}  [{}]", ext.title, ext.kind.label());
        let title_shaped = p.styled(&title_str, BODY, Some(text_w));
        let desc_shaped = p.styled(ext.description, CAPTION, Some(text_w));
        let req_str = format!("{}  ·  {}", ext.requirement, status_label);
        let req_shaped = p.styled(&req_str, CAPTION, Some(text_w));

        let content_h = title_shaped.height
            + p.s(SPACE[1])
            + desc_shaped.height
            + p.s(SPACE[1])
            + req_shaped.height;
        let card_h = content_h + card_pad * 2.0;
        let card_rect = Rect::new(x, y, w, card_h);
        p.rect(
            card_rect,
            rgba(t.surface, 0.7),
            Some(rgba(t.border, 0.6)),
            p.s(radius_md()),
            clip,
        );

        let tx = x + card_pad;
        let mut ty = y + card_pad;
        p.emit(&title_shaped, tx, ty, p.fg(1.0), clip);
        ty += title_shaped.height + p.s(SPACE[1]);
        p.emit(&desc_shaped, tx, ty, rgba(t.text_muted, 0.95), clip);
        ty += desc_shaped.height + p.s(SPACE[1]);
        p.emit(&req_shaped, tx, ty, status_color, clip);

        // Action button on the right side of the card.
        let btn_x = (x + w - card_pad - p.s(96.0)).max(tx + text_w + p.s(SPACE[2]));
        let btn_y = y + (card_h - p.s(28.0)) * 0.5;
        match status {
            ExtensionStatus::NotInstalled | ExtensionStatus::NeedsRepair => {
                controls::draw_button(
                    p,
                    ui,
                    hits,
                    btn_x,
                    btn_y,
                    if status == ExtensionStatus::NeedsRepair {
                        "Repair"
                    } else {
                        "Install"
                    },
                    None,
                    ButtonStyle::Primary,
                    WidgetId::SettingsButton(SettingsButton::InstallExtension(i as u16)),
                    clip,
                );
            }
            ExtensionStatus::InstalledManaged => {
                controls::draw_button(
                    p,
                    ui,
                    hits,
                    btn_x,
                    btn_y,
                    "Uninstall",
                    None,
                    ButtonStyle::Danger,
                    WidgetId::SettingsButton(SettingsButton::UninstallExtension(i as u16)),
                    clip,
                );
            }
            ExtensionStatus::InstalledExternal => {
                let ext_lbl = p.styled("In PATH", CAPTION, None);
                p.emit(
                    &ext_lbl,
                    btn_x,
                    btn_y + p.s(6.0),
                    rgba(t.success, 0.95),
                    clip,
                );
            }
            ExtensionStatus::Busy => {
                let busy_lbl = p.styled("Working\u{2026}", CAPTION, None);
                p.emit(
                    &busy_lbl,
                    btn_x,
                    btn_y + p.s(6.0),
                    rgba(t.accent, 0.95),
                    clip,
                );
            }
        }

        y += card_h + card_gap;
    }

    y - y0
}

/// Settings › Files › Code Editor › Snippets (SPEC 26).
#[allow(clippy::too_many_arguments)]
fn render_snippets_section(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &SettingsState,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    use crate::files::snippets::{KNOWN_SNIPPET_LANGUAGES, SnippetIndex, UserSnippet};

    let t = *p.tokens();
    let mut y = y0;
    let langs = KNOWN_SNIPPET_LANGUAGES;
    let lang = langs[state.snippet_lang_idx % langs.len()];

    let sub = p.styled("Snippets", BODY, Some(w));
    p.emit(&sub, x, y, p.fg(1.0), clip);
    y += sub.height + p.s(SPACE[2]);

    // Toolbar: language selector, Export, Import, Restore defaults, Edit in JSON.
    let lang_label = format!("Language: {lang}");
    let mut bx = x;
    let btn_gap = p.s(SPACE[2]);
    let buttons = [
        (lang_label.as_str(), SettingsButton::CycleSnippetLang),
        ("Export snippets\u{2026}", SettingsButton::ExportSnippets),
        ("Import snippets\u{2026}", SettingsButton::ImportSnippets),
        ("Restore defaults", SettingsButton::RestoreDefaultSnippets),
        ("Edit JSON", SettingsButton::OpenSnippetsJson),
    ];
    let mut row_h = 0.0f32;
    for (label, btn) in buttons {
        let r = controls::draw_button(
            p,
            ui,
            hits,
            bx,
            y,
            label,
            None,
            ButtonStyle::Normal,
            WidgetId::SettingsButton(btn),
            clip,
        );
        bx += r.w + btn_gap;
        row_h = row_h.max(r.h);
        if bx > x + w - p.s(120.0) {
            bx = x;
            y += row_h + p.s(SPACE[2]);
            row_h = 0.0;
        }
    }
    if row_h > 0.0 {
        y += row_h + p.s(SPACE[2]);
    }

    // List active snippets for the selected language.
    let by_lang: std::collections::BTreeMap<String, Vec<UserSnippet>> =
        serde_json::from_value(value_at(&state.values, "code_editor.snippets.by_language").clone())
            .unwrap_or_default();
    let enabled = value_at(&state.values, "code_editor.snippets.enabled")
        .as_bool()
        .unwrap_or(true);
    let idx = SnippetIndex::build(enabled, &by_lang);
    let entries = idx.entries_for_language(lang);
    if entries.is_empty() {
        let empty = p.styled(
            &format!("No snippets configured for '{lang}'. Use Import snippets or Edit JSON to add custom snippets."),
            CAPTION,
            Some(w),
        );
        p.emit(&empty, x, y, rgba(t.text_muted, 1.0), clip);
        y += empty.height + p.s(SPACE[1]);
    } else {
        for entry in entries.iter().take(12) {
            let source = if entry.is_builtin {
                "built-in"
            } else {
                "custom"
            };
            let desc = if entry.description.is_empty() {
                format!("{}  ({source})", entry.prefix)
            } else {
                format!("{}  —  {}  ({source})", entry.prefix, entry.description)
            };
            let row = p.styled(&desc, CAPTION, Some(w));
            p.emit(&row, x + p.s(SPACE[2]), y, rgba(t.text_muted, 0.95), clip);
            y += row.height + p.s(SPACE[1]);
        }
    }
    y - y0
}

/// `Clear saved session` (two clicks) and what it does; the saved output
/// is not encrypted, so the page says it.
#[allow(clippy::too_many_arguments)]
fn clear_session_button(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &SettingsState,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let t = *p.tokens();
    let mut y = y0;
    let (label, style) = if state.confirm == Some(ConfirmTarget::ClearSession) {
        ("Click again to clear", ButtonStyle::Danger)
    } else {
        ("Clear saved session", ButtonStyle::Normal)
    };
    let r = controls::draw_button(
        p,
        ui,
        hits,
        x,
        y,
        label,
        None,
        style,
        WidgetId::SettingsButton(SettingsButton::ClearSavedSession),
        clip,
    );
    y += r.h + p.s(SPACE[2]);
    for text in [
        "Forget the saved tabs and output. The current tabs are saved again on the next change.",
        "The saved output is plain text in the data folder and may hold secrets printed in the terminal. Set Saved lines per tab to 0 to save none.",
    ] {
        let shaped = p.styled(text, CAPTION, Some(w));
        p.emit(&shaped, x, y, rgba(t.text_muted, 1.0), clip);
        y += shaped.height + p.s(SPACE[1]);
    }
    y - y0
}

/// One field row: label column, `↺` and its control. Returns its height.
#[allow(clippy::too_many_arguments)]
pub fn render_field(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &mut SettingsState,
    id: u16,
    field: &FieldDesc,
    x: f32,
    y: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let theme = p.theme;
    let value = value_at(&state.values, field.path).clone();
    let modified =
        !matches!(field.kind, FieldKind::ReadOnly) && is_modified(&state.values, field.path);
    let reset = modified.then_some(part(id, ControlPart::Reset));
    let row = controls::draw_row(
        p,
        ui,
        hits,
        clip,
        x,
        y,
        w,
        field.label,
        field.help,
        field.path,
        reset,
    );
    let rect = row.control;
    let edit = state
        .edit
        .as_ref()
        .filter(|(e, _)| *e == WidgetId::SettingsField(id))
        .map(|(_, e)| e);
    let mut height = row.height;
    match field.kind {
        FieldKind::Bool => controls::draw_toggle(
            p,
            ui,
            hits,
            rect,
            value.as_bool().unwrap_or(false),
            WidgetId::SettingsField(id),
            clip,
        ),
        FieldKind::Int { .. } | FieldKind::Float { slider: false, .. } => controls::draw_number(
            p,
            ui,
            hits,
            rect,
            &controls::format_number(&value),
            edit,
            edit.is_some() && state.edit_error,
            id,
            clip,
        ),
        FieldKind::OptFloat { .. } => controls::draw_number(
            p,
            ui,
            hits,
            rect,
            &if value.is_null() {
                "Auto".to_owned()
            } else {
                controls::format_number(&value)
            },
            edit,
            edit.is_some() && state.edit_error,
            id,
            clip,
        ),
        FieldKind::Float { slider: true, .. } => {
            let fraction = slider_fraction(state, id, &value);
            let text = slider_text(state, id, &value);
            let track = controls::draw_slider(p, ui, hits, rect, fraction, &text, id, clip);
            state.tracks.push((id, track));
        }
        FieldKind::Choice(_) | FieldKind::Theme | FieldKind::Profile | FieldKind::Editor => {
            let open = state.dropdown.as_ref().is_some_and(|(d, _)| d.owner == id);
            controls::draw_dropdown(
                p,
                ui,
                hits,
                rect,
                &match (field.kind, state.editor_label.as_ref()) {
                    (FieldKind::Editor, Some(name)) => name.clone(),
                    _ => dropdown_label(field.kind, &value),
                },
                open,
                id,
                clip,
            );
            if matches!(field.kind, FieldKind::Theme) {
                let gy = rect.bottom() + p.s(SPACE[3]);
                let b = controls::draw_button(
                    p,
                    ui,
                    hits,
                    rect.x,
                    gy,
                    "Open theme gallery",
                    Some(Icon::ChevronRight),
                    ButtonStyle::Normal,
                    WidgetId::SettingsButton(SettingsButton::ThemeGallery),
                    clip,
                );
                height = height.max(b.bottom() - y);
            }
        }
        FieldKind::Text => controls::draw_text_field(
            p,
            hits,
            rect,
            value.as_str().unwrap_or_default(),
            edit,
            "",
            false,
            WidgetId::SettingsField(id),
            clip,
        ),
        FieldKind::FontFamily => {
            let open = state.font_picker.as_ref().is_some_and(|f| f.field == id);
            controls::draw_dropdown(
                p,
                ui,
                hits,
                rect,
                value.as_str().unwrap_or(font_picker::SYSTEM_DEFAULT),
                open,
                id,
                clip,
            );
        }
        FieldKind::OptText => controls::draw_text_field(
            p,
            hits,
            rect,
            value.as_str().unwrap_or_default(),
            edit,
            if field.path == "source_control.ai.system_prompt" {
                "Bundled prompt (Conventional Commits in English)"
            } else {
                "System default"
            },
            false,
            WidgetId::SettingsField(id),
            clip,
        ),
        FieldKind::AiModel => {
            let open = state.ai.picker.as_ref().is_some_and(|m| m.field == id);
            let label = value
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("Choose a model");
            controls::draw_dropdown(p, ui, hits, rect, label, open, id, clip);
        }
        FieldKind::ReadOnly => {
            let t = p.text(
                &controls::format_number(&value),
                UiFont::Mono,
                13.0,
                400,
                None,
            );
            p.emit(
                &t,
                rect.right() - t.width,
                rect.y + ((rect.h - t.height) * 0.5).floor(),
                rgba(theme.foreground, 0.85),
                clip,
            );
        }
        FieldKind::Composite => {}
    }
    height
}

/// The Files page's list of detected editors (name and path) and
/// `Rescan`. Returns the height used.
#[allow(clippy::too_many_arguments)]
fn detected_editors(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    ctx: &PageContext,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let t = *p.tokens();
    let mut y = y0;
    let title = p.styled("Detected editors", LABEL_STRONG, Some(w));
    p.emit(&title, x, y, p.fg(1.0), clip);
    y += title.height + p.s(SPACE[3]);
    let line = |p: &mut Painter, text: &str, style, color, y: &mut f32| {
        let shaped = p.styled(text, style, Some(w));
        p.emit(&shaped, x, *y, color, clip);
        *y += shaped.height;
    };
    if ctx.editors_scanning {
        line(
            p,
            "Detecting editors…",
            BODY,
            rgba(t.text_muted, 1.0),
            &mut y,
        );
    } else if ctx.editors.is_empty() {
        line(
            p,
            "No editor found: files open with the system default app. Choose \"Custom\" and set `external_editor.custom` in the config.json page.",
            BODY,
            rgba(t.text_muted, 1.0),
            &mut y,
        );
    } else {
        let icon_px = p.s(ICON_MD);
        let text_x = x + icon_px + p.s(SPACE[3]);
        let text_w = (w - (text_x - x)).max(0.0);
        for editor in &ctx.editors {
            let name = p.styled(&editor.name, BODY, Some(text_w));
            let path = p.styled(&editor.program.display().to_string(), CAPTION, Some(text_w));
            let height = name.height + path.height;
            let slot = Rect::new(x, y, icon_px, height);
            match crate::ui::brands::editor_brand(&editor.id) {
                Some(brand) => p.brand(brand, slot, icon_px, 1.0, clip),
                None => {
                    let muted = rgba(t.text_muted, 1.0);
                    p.icon(Icon::FileCode, slot, icon_px, muted, clip);
                }
            }
            p.emit(&name, text_x, y, p.fg(1.0), clip);
            p.emit(
                &path,
                text_x,
                y + name.height,
                rgba(t.text_muted, 1.0),
                clip,
            );
            y += height + p.s(SPACE[2]);
        }
    }
    y += p.s(SPACE[3]);
    let r = controls::draw_button(
        p,
        ui,
        hits,
        x,
        y,
        "Rescan",
        Some(Icon::RotateCcw),
        ButtonStyle::Normal,
        WidgetId::SettingsButton(SettingsButton::RescanEditors),
        clip,
    );
    r.bottom() - y0
}

/// History page buttons (SPEC 09 actions). Returns the height used.
#[allow(clippy::too_many_arguments)]
fn history_buttons(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &SettingsState,
    ctx: &PageContext,
    x: f32,
    y: f32,
    clip: Rect,
) -> f32 {
    let gap = p.s(SPACE[3]);
    let pause_label = if ctx.history_paused {
        "Resume history"
    } else {
        "Pause history"
    };
    let armed = |t| state.confirm == Some(t);
    let buttons = [
        (
            pause_label,
            SettingsButton::PauseHistory,
            ButtonStyle::Normal,
        ),
        if armed(ConfirmTarget::ClearHistory) {
            (
                "Click again to clear",
                SettingsButton::ClearHistory,
                ButtonStyle::Danger,
            )
        } else {
            (
                "Clear history",
                SettingsButton::ClearHistory,
                ButtonStyle::Normal,
            )
        },
        if armed(ConfirmTarget::ResetStats) {
            (
                "Click again to reset",
                SettingsButton::ResetStats,
                ButtonStyle::Danger,
            )
        } else {
            (
                "Reset statistics",
                SettingsButton::ResetStats,
                ButtonStyle::Normal,
            )
        },
        (
            "Open statistics",
            SettingsButton::OpenStats,
            ButtonStyle::Normal,
        ),
    ];
    let mut bx = x;
    let mut h = 0.0f32;
    for (label, button, style) in buttons {
        let r = controls::draw_button(
            p,
            ui,
            hits,
            bx,
            y,
            label,
            None,
            style,
            WidgetId::SettingsButton(button),
            clip,
        );
        bx = r.right() + gap;
        h = h.max(r.h);
    }
    h
}
