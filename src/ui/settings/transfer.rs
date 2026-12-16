//! Export and import from the settings screen (SPEC 10): native file
//! dialogs (`rfd::AsyncFileDialog`), the `Advanced` page (export options,
//! import summary, `Open config folder`, `Reset all settings`) and theme
//! import/export.
//!
//! On Windows and macOS the dialog is created on the UI thread (macOS
//! requires the main thread) and awaited off it; on Linux `settings-worker`
//! creates it through the xdg desktop portal, falling back to
//! `data_dir/exports/` when no portal is available.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use crate::config::patch::ConfigPatch;
use crate::config::theme::Theme;
use crate::config::transfer::{ExportOptions, ImportPreview, slug};
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::text::UiFont;

use super::controls::{self, ButtonStyle, FORM_BASE};
use super::{ConfirmTarget, Outcome, Painter, SettingsAction, SettingsButton, SettingsState};
#[allow(unused_imports)]
use crate::ui::design::*;

/// `Include history` checkbox.
pub const EXPORT_HISTORY: u16 = FORM_BASE + 0x60;
/// `Include statistics` checkbox.
pub const EXPORT_STATS: u16 = FORM_BASE + 0x61;

pub fn owns(id: u16) -> bool {
    id == EXPORT_HISTORY || id == EXPORT_STATS
}

/// What a file dialog is for.
#[derive(Debug, Clone, PartialEq)]
pub enum DialogKind {
    ExportSettings(ExportOptions),
    ImportSettings,
    ExportTheme(Box<Theme>),
    ImportTheme,
}

impl DialogKind {
    fn saves(&self) -> bool {
        matches!(self, Self::ExportSettings(_) | Self::ExportTheme(_))
    }

    /// File name the save dialog suggests.
    pub fn suggested_name(&self) -> String {
        match self {
            Self::ExportTheme(theme) => format!("{}.json", slug(&theme.name)),
            _ => "xlr8-settings.json".to_owned(),
        }
    }
}

/// The dialog's result, awaited off the UI thread.
pub type DialogFuture = Pin<Box<dyn Future<Output = Option<rfd::FileHandle>> + Send>>;

/// Creates the native dialog for `kind` (it opens at once; nothing blocks).
/// `parent` makes it modal to the xlr8 window where the platform allows.
pub fn dialog_future<W>(kind: &DialogKind, parent: Option<&W>) -> DialogFuture
where
    W: winit::raw_window_handle::HasWindowHandle + winit::raw_window_handle::HasDisplayHandle,
{
    let mut dialog = rfd::AsyncFileDialog::new().add_filter("JSON", &["json"]);
    if let Some(parent) = parent {
        dialog = dialog.set_parent(parent);
    }
    if kind.saves() {
        Box::pin(dialog.set_file_name(kind.suggested_name()).save_file())
    } else {
        Box::pin(dialog.pick_file())
    }
}

/// Whether the xdg desktop portal (which `rfd` uses on Linux) is installed
/// and a session bus is there to reach it. Checks files only: no D-Bus
/// call, no subprocess.
pub fn portal_available() -> bool {
    let bus = std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some()
        || std::env::var_os("XDG_RUNTIME_DIR")
            .is_some_and(|dir| Path::new(&dir).join("bus").exists());
    let data_dirs = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
    let service = data_dirs.split(':').any(|dir| {
        Path::new(dir)
            .join("dbus-1/services/org.freedesktop.portal.Desktop.service")
            .exists()
    });
    bus && service
}

/// Where an export goes when no dialog can be shown:
/// `data_dir/exports/xlr8-settings-<unix_ts>.json` (or the theme's slug).
pub fn fallback_path(data_dir: &Path, kind: &DialogKind, unix_ts: u64) -> PathBuf {
    let name = match kind {
        DialogKind::ExportTheme(theme) => format!("{}-{unix_ts}.json", slug(&theme.name)),
        _ => format!("xlr8-settings-{unix_ts}.json"),
    };
    data_dir.join("exports").join(name)
}

// ---------------------------------------------------------------------------
// Advanced page input

/// Clicks on the `Advanced` page controls and the import summary.
pub fn press_button(state: &mut SettingsState, button: SettingsButton, out: &mut Outcome) {
    out.redraw = true;
    match button {
        SettingsButton::ExportSettings => {
            let options = ExportOptions {
                history: state.export_history,
                stats: state.export_stats,
            };
            out.actions
                .push(SettingsAction::Dialog(DialogKind::ExportSettings(options)));
            // The boxes start unchecked every time (the bundle is meant to
            // be shared; history may hold secrets).
            state.export_history = false;
            state.export_stats = false;
        }
        SettingsButton::ImportSettings => {
            state.import_preview = None;
            out.actions
                .push(SettingsAction::Dialog(DialogKind::ImportSettings));
        }
        SettingsButton::ConfirmImport => {
            if let Some((path, _)) = state.import_preview.take() {
                out.actions.push(SettingsAction::ImportBundle(path));
            }
        }
        SettingsButton::CancelImport => state.import_preview = None,
        SettingsButton::ImportTheme => {
            out.actions
                .push(SettingsAction::Dialog(DialogKind::ImportTheme));
        }
        SettingsButton::OpenConfigFolder => out.actions.push(SettingsAction::OpenConfigFolder),
        SettingsButton::ResetAll => {
            if state.confirm == Some(ConfirmTarget::ResetAll) {
                state.confirm = None;
                state.emit_patch(ConfigPatch::ResetAll, out);
            } else {
                state.confirm = Some(ConfirmTarget::ResetAll);
            }
        }
        _ => {}
    }
}

/// The export checkboxes.
pub fn press(state: &mut SettingsState, id: u16, out: &mut Outcome) {
    out.redraw = true;
    match id {
        EXPORT_HISTORY => state.export_history = !state.export_history,
        EXPORT_STATS => state.export_stats = !state.export_stats,
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Drawing

/// The `Advanced` page below its fields. Returns the height used.
#[allow(clippy::too_many_arguments)]
pub fn render_advanced(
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
    let mut y = y0 + p.s(SPACE[3]);
    let heading = |p: &mut Painter, y: &mut f32, text: &str| {
        let t = p.styled(text, TITLE, None);
        p.emit(&t, x, *y, rgba(theme.foreground, 1.0), clip);
        *y += t.height + p.s(SPACE[4]);
    };

    heading(p, &mut y, "Export and import");
    for (id, label, help, on) in [
        (
            EXPORT_HISTORY,
            "Include history",
            "Commands you ran. May contain secrets: leave it out when sharing.",
            state.export_history,
        ),
        (
            EXPORT_STATS,
            "Include statistics",
            "Usage statistics (stats.json).",
            state.export_stats,
        ),
    ] {
        let row = controls::draw_row(p, ui, hits, clip, x, y, w, label, help, "", None);
        controls::draw_toggle(
            p,
            ui,
            hits,
            row.control,
            on,
            WidgetId::SettingsField(id),
            clip,
        );
        y += row.height + p.s(SPACE[4]);
    }
    let gap = p.s(SPACE[3]);
    let b = controls::draw_button(
        p,
        ui,
        hits,
        x,
        y,
        "Export settings…",
        Some(Icon::Download),
        ButtonStyle::Primary,
        WidgetId::SettingsButton(SettingsButton::ExportSettings),
        clip,
    );
    let b2 = controls::draw_button(
        p,
        ui,
        hits,
        b.right() + gap,
        y,
        "Import settings…",
        Some(Icon::Upload),
        ButtonStyle::Normal,
        WidgetId::SettingsButton(SettingsButton::ImportSettings),
        clip,
    );
    y = b2.bottom() + p.s(SPACE[5]);

    if let Some((path, preview)) = &state.import_preview {
        y += render_preview(p, ui, hits, path, preview, x, y, w, clip) + p.s(SPACE[5]);
    }

    heading(p, &mut y, "Files");
    let b = controls::draw_button(
        p,
        ui,
        hits,
        x,
        y,
        "Open config folder",
        Some(Icon::Folder),
        ButtonStyle::Normal,
        WidgetId::SettingsButton(SettingsButton::OpenConfigFolder),
        clip,
    );
    y = b.bottom() + p.s(SPACE[5]);

    heading(p, &mut y, "Reset");
    let note = p.text(
        "Writes { \"version\": 1 } to config.json and keeps the old file as config.json.bak. Themes, history and statistics stay.",
        UiFont::Sans,
        12.0,
        400,
        Some(w),
    );
    p.emit(&note, x, y, rgba(theme.foreground, 0.65), clip);
    y += note.height + p.s(SPACE[3]);
    let armed = state.confirm == Some(ConfirmTarget::ResetAll);
    let (label, style) = if armed {
        ("Click again to reset everything", ButtonStyle::Danger)
    } else {
        ("Reset all settings", ButtonStyle::Normal)
    };
    let b = controls::draw_button(
        p,
        ui,
        hits,
        x,
        y,
        label,
        Some(Icon::RotateCcw),
        style,
        WidgetId::SettingsButton(SettingsButton::ResetAll),
        clip,
    );
    b.bottom() - y0
}

/// Summary of a bundle before importing it, with `Import` / `Cancel`.
#[allow(clippy::too_many_arguments)]
fn render_preview(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    path: &Path,
    preview: &ImportPreview,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let theme = p.theme;
    let pad = p.s(SPACE[5]);
    let inner_w = w - pad * 2.0;
    let mut lines: Vec<(String, [f32; 4])> = Vec::new();
    let normal = rgba(theme.foreground, 0.85);
    let warn = rgba(theme.ui.warning, 1.0);
    if preview.has_config {
        lines.push((
            "config.json (the current one is kept as config.json.bak)".into(),
            normal,
        ));
    }
    lines.push((
        match preview.themes.len() {
            0 => "No themes".to_owned(),
            1 => format!("1 theme: {}", preview.themes[0]),
            n => format!("{n} themes: {}", preview.themes.join(", ")),
        },
        normal,
    ));
    for name in &preview.overwrites {
        lines.push((format!("Replaces your theme “{name}”"), warn));
    }
    lines.push((
        format!(
            "History: {} · Statistics: {}",
            if preview.history {
                "included (merged)"
            } else {
                "not included"
            },
            if preview.stats {
                "included (replaces)"
            } else {
                "not included"
            }
        ),
        normal,
    ));
    for w in &preview.warnings {
        lines.push((format!("{}: {}", w.path, w.message), warn));
    }

    // Measure, then draw the card behind the text.
    let title = p.styled(
        &format!(
            "Import {}?",
            path.file_name().unwrap_or_default().to_string_lossy()
        ),
        TITLE,
        Some(inner_w),
    );
    let shaped: Vec<_> = lines
        .iter()
        .map(|(t, c)| (p.styled(t, CAPTION, Some(inner_w)), *c))
        .collect();
    let ch = controls::control_height(p);
    let text_h: f32 = shaped.iter().map(|(t, _)| t.height + p.s(SPACE[1])).sum();
    let h = pad * 2.0 + title.height + p.s(SPACE[3]) + text_h + p.s(SPACE[4]) + ch;
    let card = Rect::new(x, y0, w, h);
    let r = p.s(radius_lg());
    p.rect(
        card,
        rgba(theme.ui.surface_elevated, 1.0),
        Some(rgba(theme.ui.accent, 1.0)),
        r,
        clip,
    );
    let mut y = y0 + pad;
    p.emit(&title, x + pad, y, rgba(theme.foreground, 1.0), clip);
    y += title.height + p.s(SPACE[3]);
    for (t, c) in &shaped {
        p.emit(t, x + pad, y, *c, clip);
        y += t.height + p.s(SPACE[1]);
    }
    y += p.s(SPACE[4]);
    let b = controls::draw_button(
        p,
        ui,
        hits,
        x + pad,
        y,
        "Import",
        Some(Icon::Upload),
        ButtonStyle::Primary,
        WidgetId::SettingsButton(SettingsButton::ConfirmImport),
        clip,
    );
    controls::draw_button(
        p,
        ui,
        hits,
        b.right() + p.s(SPACE[3]),
        y,
        "Cancel",
        None,
        ButtonStyle::Normal,
        WidgetId::SettingsButton(SettingsButton::CancelImport),
        clip,
    );
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::config::theme::Variant;
    use crate::ui::settings::fields::SettingsPage;

    fn state() -> SettingsState {
        let values = serde_json::to_value(Config::default()).unwrap();
        SettingsState::new(SettingsPage::Advanced, std::time::Instant::now(), values)
    }

    #[test]
    fn export_uses_the_boxes_then_unchecks_them() {
        let mut s = state();
        let mut out = Outcome::default();
        press(&mut s, EXPORT_HISTORY, &mut out);
        press_button(&mut s, SettingsButton::ExportSettings, &mut out);
        assert_eq!(
            out.actions,
            [SettingsAction::Dialog(DialogKind::ExportSettings(
                ExportOptions {
                    history: true,
                    stats: false
                }
            ))]
        );
        assert!(!s.export_history && !s.export_stats);
    }

    #[test]
    fn import_needs_the_summary_confirmation() {
        let mut s = state();
        s.import_preview = Some((PathBuf::from("x.json"), ImportPreview::default()));
        let mut out = Outcome::default();
        press_button(&mut s, SettingsButton::CancelImport, &mut out);
        assert!(out.actions.is_empty() && s.import_preview.is_none());
        s.import_preview = Some((PathBuf::from("x.json"), ImportPreview::default()));
        press_button(&mut s, SettingsButton::ConfirmImport, &mut out);
        assert_eq!(
            out.actions,
            [SettingsAction::ImportBundle(PathBuf::from("x.json"))]
        );
    }

    #[test]
    fn reset_all_needs_two_clicks() {
        let mut s = state();
        let mut out = Outcome::default();
        press_button(&mut s, SettingsButton::ResetAll, &mut out);
        assert!(out.actions.is_empty());
        press_button(&mut s, SettingsButton::ResetAll, &mut out);
        assert_eq!(out.actions, [SettingsAction::Patch(ConfigPatch::ResetAll)]);
    }

    #[test]
    fn suggested_names_and_fallback_paths() {
        let mut theme = Theme::base(Variant::Dark);
        theme.name = "Solar Flare".into();
        let kind = DialogKind::ExportTheme(Box::new(theme));
        assert_eq!(kind.suggested_name(), "solar-flare.json");
        assert_eq!(
            DialogKind::ExportSettings(ExportOptions::default()).suggested_name(),
            "xlr8-settings.json"
        );
        let data = Path::new("data");
        assert_eq!(
            fallback_path(
                data,
                &DialogKind::ExportSettings(ExportOptions::default()),
                42
            ),
            data.join("exports").join("xlr8-settings-42.json")
        );
        assert_eq!(
            fallback_path(data, &kind, 7),
            data.join("exports").join("solar-flare-7.json")
        );
    }
}
