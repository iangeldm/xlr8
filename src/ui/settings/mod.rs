//! Settings screen (SPEC 10): full-window overlay with categories, controls,
//! theme gallery, keybinding editor and `config.json` editor.
//!
//! Layout: a header (title, search box, `×`), the category column on the
//! left and the scrollable page on the right. The overlay is opaque
//! (`ui.surface`): while it is open the terminal underneath is not redrawn
//! for PTY output and no key or click reaches it. Closed, it costs nothing:
//! `App` holds `Option<SettingsState>` and drops it on close.

pub mod ai_page;
pub mod color_picker;
pub mod controls;
pub mod customize;
pub mod fields;
pub mod font_picker;
pub mod interact;
pub mod json_page;
pub mod keybindings;
mod pages;
pub mod profiles;
pub mod remote;
mod search;
#[cfg(feature = "sql")]
pub mod sql;
pub mod ssh;
pub mod theme_editor;
pub mod themes;
pub mod transfer;
pub mod worker;

use crate::extensions::ExtensionSet;
#[allow(unused_imports)]
use crate::ui::design::*;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use serde_json::Value;
use winit::window::CursorIcon;

use crate::bindings::Action;
use crate::config::code_theme::CodeTheme;
use crate::config::patch::ConfigPatch;
use crate::config::theme::Theme;
use crate::renderer::Renderer;

use self::controls::{DropdownState, LineEdit};
use self::fields::SettingsPage;
use self::font_picker::FontPicker;
use super::design::{
    self, BODY, HEADING, ICON_MD, SPACE, TITLE, metric_control_h, metric_input_h, metric_row_h,
};
use super::icons::Icon;
use super::layout::{Rect, rgba};
use super::primitives::UiDrawList;
use super::state::{HitRegion, UiState, WidgetId};
use super::text::{TextCache, UiFont};
use super::widgets;

/// Problem found in the config.json editor text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub line: usize, // 0-based
    pub col: usize,
    pub severity: Severity,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

/// Buttons of the settings screen that are not tied to a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsButton {
    Close,
    /// `Open theme gallery` under the theme dropdown.
    ThemeGallery,
    PauseHistory,
    ClearHistory,
    ResetStats,
    OpenStats,
    NewProfile,
    /// A button of the SSH page (SPEC 36).
    Ssh(ssh::SshOp),
    #[cfg(feature = "sql")]
    Sql(sql::SqlOp),
    /// Operation on a row of the profile list.
    Profile(u16, profiles::ProfileOp),
    /// Operation on a row of the keybinding list.
    Key(Action, keybindings::KeyOp),
    /// Leaves the theme editor.
    ThemeBack,
    /// Customize: the light (`true`) or dark colors.
    CustomizeVariant(bool),
    /// Customize: drop every color override of the variant.
    CustomizeResetColors,
    /// Customize: dock the panels where `layout.panels` says.
    ResetPanelPositions,
    ExportSettings,
    ImportSettings,
    /// `Import` in the import summary.
    ConfirmImport,
    CancelImport,
    ImportTheme,
    OpenConfigFolder,
    /// `Open folder` of the code themes (SPEC 22).
    OpenCodeThemesFolder,
    ResetAll,
    JsonSave,
    JsonDiscard,
    JsonCancel,
    JsonReload,
    JsonKeepMine,
    /// `Rescan` on the Files page (SPEC 13).
    RescanEditors,
    /// `Clear saved session` on the Session page (SPEC 14).
    ClearSavedSession,
    /// Source Control page (SPEC 17): save the typed API key.
    AiKeySave,
    /// Remove the API key from the keyring.
    AiKeyRemove,
    /// A minimal request with the key and the model.
    AiTest,
    /// Save the configured `:batch` model without its variant (SPEC 39).
    AiUseChatModel,
    /// Files › Snippets (SPEC 26): cycle language filter.
    CycleSnippetLang,
    /// Files › Snippets (SPEC 26): export snippets JSON.
    ExportSnippets,
    /// Files › Snippets (SPEC 26): import xlr8 or VS Code snippets JSON.
    ImportSnippets,
    /// Files › Snippets (SPEC 26): restore default snippets (clear user overrides).
    RestoreDefaultSnippets,
    /// Files › Snippets (SPEC 26): open config.json editor to edit snippets.
    OpenSnippetsJson,
    /// Extensions page (SPEC 26): install extension at index.
    InstallExtension(u16),
    /// Extensions page (SPEC 26): uninstall managed extension at index.
    UninstallExtension(u16),
    /// Extensions page (SPEC 26): re-scan installed extensions.
    RefreshExtensions,
    /// A button of the Remote page (SPEC 29).
    Remote(remote::RemoteButton),
}

/// Destructive buttons waiting for their second click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmTarget {
    ClearHistory,
    ResetStats,
    /// `Clear saved session` (SPEC 14).
    ClearSession,
    /// Row of the profile list.
    DeleteProfile(u16),
    /// The host selected on the SSH page.
    DeleteSshHost,
    /// The connection in the SQL page's form.
    #[cfg(feature = "sql")]
    DeleteSqlConnection,
    /// Card of the theme gallery.
    DeleteTheme(u16),
    ResetAll,
    /// Row of the Remote page's device list.
    RevokeDevice(u16),
}

impl ConfirmTarget {
    /// The widget that confirms this target with its second click.
    pub fn widget(self) -> WidgetId {
        match self {
            ConfirmTarget::ClearHistory => WidgetId::SettingsButton(SettingsButton::ClearHistory),
            ConfirmTarget::ResetStats => WidgetId::SettingsButton(SettingsButton::ResetStats),
            ConfirmTarget::ClearSession => {
                WidgetId::SettingsButton(SettingsButton::ClearSavedSession)
            }
            #[cfg(feature = "sql")]
            ConfirmTarget::DeleteSqlConnection => {
                WidgetId::SettingsButton(SettingsButton::Sql(sql::SqlOp::Delete))
            }
            ConfirmTarget::DeleteSshHost => {
                WidgetId::SettingsButton(SettingsButton::Ssh(ssh::SshOp::Delete))
            }
            ConfirmTarget::DeleteProfile(row) => {
                WidgetId::SettingsButton(SettingsButton::Profile(row, profiles::ProfileOp::Delete))
            }
            ConfirmTarget::ResetAll => WidgetId::SettingsButton(SettingsButton::ResetAll),
            ConfirmTarget::RevokeDevice(row) => {
                WidgetId::SettingsButton(SettingsButton::Remote(remote::RemoteButton::Revoke(row)))
            }
            ConfirmTarget::DeleteTheme(card) => {
                WidgetId::ThemeCardAction(card as usize, themes::ThemeAction::Delete)
            }
        }
    }
}

/// One card of the theme gallery.
#[derive(Debug, Clone, PartialEq)]
pub struct ThemeCard {
    pub theme: Arc<Theme>,
    pub bundled: bool,
    /// File of a user theme.
    pub file: Option<PathBuf>,
}

/// What the settings screen asks `App` to do.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingsAction {
    /// Send to `settings-worker`.
    Patch(ConfigPatch),
    /// Run an existing action (history buttons).
    Perform(Action),
    /// Close the settings screen.
    Close,
    /// Paste the clipboard into the text field being edited.
    PasteField,
    /// The font picker opened: fill `SettingsState::fonts` (once per run).
    NeedFonts,
    /// A theme file operation for `settings-worker`.
    ThemeFile(themes::ThemeFileOp),
    /// The edited theme is the active one: show it now, before its file
    /// is written.
    PreviewTheme(Box<Theme>),
    /// Dock the side panels at their configured sides (SPEC 27).
    ResetPanels,
    /// Something the SSH page needs done off the UI thread (SPEC 36).
    Ssh(ssh::SshCommand),
    /// Something the SQL page needs done off the UI thread (SPEC 37).
    #[cfg(feature = "sql")]
    Sql(sql::SqlCommand),
    /// Open a native file dialog.
    Dialog(transfer::DialogKind),
    /// Export user snippets to a JSON file (SPEC 26).
    ExportSnippets,
    /// Import xlr8 or VS Code snippets from a JSON file (SPEC 26).
    ImportSnippets {
        default_language: String,
    },
    /// Restore built-in snippets by clearing user overrides (SPEC 26).
    RestoreDefaultSnippets,
    /// Install an optional LSP server or linter into `<data_dir>/extensions/` (SPEC 26).
    InstallExtension(&'static str),
    /// Uninstall a managed LSP server or linter from `<data_dir>/extensions/` (SPEC 26).
    UninstallExtension(&'static str),
    /// Re-scan installed extensions in the background (SPEC 26).
    RefreshExtensions,
    /// The Remote page (SPEC 29).
    Remote(remote::RemoteCommand),
    /// Import the inspected bundle.
    ImportBundle(PathBuf),
    OpenConfigFolder,
    OpenCodeThemesFolder,
    /// Write the config.json page's text.
    SaveConfig(String),
    Toast {
        message: String,
        error: bool,
    },
    /// Put text on the clipboard.
    Copy(String),
    /// Paste the clipboard into the config.json page.
    Paste,
    /// Detect the external editors again (SPEC 13).
    RescanEditors,
    /// The model picker opened: load OpenRouter's list (SPEC 17).
    NeedModels,
    /// Save this API key in the keyring.
    SaveApiKey(String),
    /// Remove the API key from the keyring.
    RemoveApiKey,
    /// «Test» with this model.
    TestAi(String),
}

/// Result of an input event on the settings screen.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    pub redraw: bool,
    pub actions: Vec<SettingsAction>,
}

impl Outcome {
    pub fn redraw() -> Self {
        Self {
            redraw: true,
            actions: Vec::new(),
        }
    }
}

/// App data the pages show but do not own.
#[derive(Debug, Clone, Default)]
pub struct PageContext {
    /// Theme names for the theme dropdown.
    pub theme_names: Vec<String>,
    /// Visible shell profiles for `default_profile`.
    pub profile_names: Vec<String>,
    pub history_paused: bool,
    /// Profiles found on the system (SPEC 05).
    pub detected_profiles: Vec<profiles::DetectedProfile>,
    /// Detection finished.
    pub profiles_ready: bool,
    /// Command of the platform default profile (prefills `New profile`).
    pub default_command: String,
    /// `themes/` (where duplicated themes are written).
    pub themes_dir: Option<PathBuf>,
    /// Installed external editors (SPEC 13), once detected.
    pub editors: Vec<crate::files::editors::DetectedEditor>,
    /// Editor detection is running.
    pub editors_scanning: bool,
}

/// A slider being dragged: its value is shown live and written on release.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SliderDrag {
    pub field: u16,
    pub track: Rect,
    pub value: f64,
}

/// State of the open settings screen.
#[derive(Debug)]
pub struct SettingsState {
    pub page: SettingsPage,
    /// The extensions that are on: the others have no page nor field.
    pub extensions: ExtensionSet,
    /// The Remote page's data and state (SPEC 29).
    pub remote: remote::RemotePage,
    /// The SSH page (SPEC 36): empty unless it is shown.
    pub ssh: ssh::SshPage,
    /// The SQL page (SPEC 37): empty unless it is shown.
    #[cfg(feature = "sql")]
    pub sql: sql::SqlPage,
    pub search: String,
    /// Page scroll in physical pixels.
    pub scroll: f32,
    pub max_scroll: f32,
    /// Scroll of the category column, which does not fit a small window.
    pub nav_scroll: f32,
    /// The category column of the last frame.
    pub nav_rect: Rect,
    pub nav_max_scroll: f32,
    pub focus: Option<WidgetId>,
    /// The focus came from the keyboard: it shows a focus ring (a click
    /// focuses without one, SPEC 12).
    pub focus_visible: bool,
    /// Scrollable page area of the last frame.
    pub content_rect: Rect,
    /// The whole screen of the last frame (the terminals' place, between
    /// the side panels): clicks and the wheel outside it go to the rest of
    /// the window.
    pub area: Rect,
    /// When the screen was opened, until its first frame is presented (for
    /// the `settings opened in N ms` log).
    pub opened_at: Option<Instant>,
    /// Effective configuration as JSON (refreshed on every reload; patched
    /// locally so a control shows its new value before the reload).
    pub values: Value,
    /// Text field being edited.
    pub edit: Option<(WidgetId, LineEdit)>,
    /// The edit does not parse (number fields): drawn in `ui.error`.
    pub edit_error: bool,
    /// Open dropdown and the JSON value of each option.
    pub dropdown: Option<(DropdownState, Vec<Value>)>,
    /// Name of the chosen external editor, as it was detected.
    pub editor_label: Option<String>,
    pub drag: Option<SliderDrag>,
    /// Slider tracks of the last frame, for clicks and drags.
    pub tracks: Vec<(u16, Rect)>,
    pub confirm: Option<ConfirmTarget>,
    /// Installed monospace families (cached by `FontSet` until restart).
    pub fonts: Option<Arc<[String]>>,
    pub font_picker: Option<FontPicker>,
    /// Profile selected in the `Profiles` page (by name, stable across
    /// reloads).
    pub profile_sel: Option<String>,
    /// Keybinding capture mode: the next key press binds this action.
    pub capture: Option<Action>,
    /// Message on the capturing row (`Add a modifier`).
    pub kb_notice: Option<(Action, &'static str)>,
    pub kb_conflict: Option<keybindings::Conflict>,
    pub kb_filter: String,
    /// `Apply to all platforms`: write `keybindings` instead of
    /// `keybindings.<os>`.
    pub kb_all: bool,
    /// Gallery cards, filled by `settings-worker` (`None` until then).
    pub themes: Option<Vec<ThemeCard>>,
    /// Theme files that could not be read.
    pub theme_warnings: Vec<String>,
    /// Bundled and user code themes (`None` until `settings-worker` answers).
    pub code_themes: Option<Vec<CodeTheme>>,
    pub theme_editor: Option<theme_editor::ThemeEditor>,
    /// The Customize page (SPEC 27).
    pub customize: customize::Customize,
    /// Export checkboxes (unchecked on every open and after each export).
    pub export_history: bool,
    pub export_stats: bool,
    /// Summary of the bundle picked for import, waiting for `Import`.
    pub import_preview: Option<(PathBuf, crate::config::transfer::ImportPreview)>,
    /// The config.json page (created when it is first shown).
    pub json: Option<json_page::JsonPage>,
    /// OpenRouter: key status, typed key, model list and picker, test.
    pub ai: ai_page::AiSettings,
    /// Selected language filter index in Settings › Files › Snippets (SPEC 26).
    pub snippet_lang_idx: usize,
    /// Detected install state per entry in `crate::lsp::extensions::EXTENSIONS` (SPEC 26).
    pub extension_statuses: Vec<crate::lsp::extensions::ExtensionStatus>,
}

impl SettingsState {
    pub fn new(page: SettingsPage, now: Instant, values: Value) -> Self {
        Self {
            page,
            extensions: ExtensionSet::all(),
            remote: remote::RemotePage::default(),
            ssh: ssh::SshPage::default(),
            #[cfg(feature = "sql")]
            sql: sql::SqlPage::default(),
            search: String::new(),
            scroll: 0.0,
            max_scroll: 0.0,
            focus: None,
            focus_visible: false,
            content_rect: Rect::default(),
            nav_scroll: 0.0,
            nav_rect: Rect::default(),
            nav_max_scroll: 0.0,
            area: Rect::default(),
            opened_at: Some(now),
            values,
            edit: None,
            edit_error: false,
            dropdown: None,
            editor_label: None,
            drag: None,
            tracks: Vec::new(),
            confirm: None,
            fonts: None,
            font_picker: None,
            profile_sel: None,
            capture: None,
            kb_notice: None,
            kb_conflict: None,
            kb_filter: String::new(),
            kb_all: false,
            themes: None,
            theme_warnings: Vec::new(),
            code_themes: None,
            theme_editor: None,
            customize: customize::Customize::default(),
            export_history: false,
            export_stats: false,
            import_preview: None,
            json: None,
            ai: ai_page::AiSettings::default(),
            snippet_lang_idx: 0,
            extension_statuses: vec![
                crate::lsp::extensions::ExtensionStatus::NotInstalled;
                crate::lsp::extensions::EXTENSIONS.len()
            ],
        }
    }

    /// Which extensions are on; the page of one that is not gives way to the
    /// first one.
    pub fn set_extensions(&mut self, on: ExtensionSet) {
        self.extensions = on;
        if self.page.extension().is_some_and(|id| !on.contains(id)) {
            self.select_page(SettingsPage::Appearance);
        }
    }

    /// Shows `page` from its top. Returns whether anything changed.
    pub fn select_page(&mut self, page: SettingsPage) -> bool {
        self.dropdown = None;
        self.font_picker = None;
        self.ai.picker = None;
        self.confirm = None;
        self.capture = None;
        self.kb_conflict = None;
        if page != SettingsPage::Themes {
            self.theme_editor = None;
        }
        if page != SettingsPage::Ssh {
            self.ssh = ssh::SshPage::default();
        }
        #[cfg(feature = "sql")]
        if page != SettingsPage::Sql {
            self.sql = sql::SqlPage::default();
        }
        if self.page == page && self.scroll == 0.0 {
            return false;
        }
        self.page = page;
        self.scroll = 0.0;
        self.max_scroll = 0.0;
        true
    }

    /// Next (`delta = 1`) or previous (`-1`) category, wrapping around.
    pub fn cycle_page(&mut self, delta: isize) -> bool {
        let all: Vec<SettingsPage> = SettingsPage::shown(self.extensions).collect();
        let i = all.iter().position(|&p| p == self.page).unwrap_or(0) as isize;
        let n = all.len() as isize;
        self.go_to(all[(i + delta).rem_euclid(n) as usize])
    }

    /// Scrolls the category column by `delta` pixels; returns whether it moved.
    pub fn scroll_nav_by(&mut self, delta: f32) -> bool {
        let next = (self.nav_scroll + delta).clamp(0.0, self.nav_max_scroll);
        if (next - self.nav_scroll).abs() < 0.5 {
            return false;
        }
        self.nav_scroll = next;
        true
    }

    /// Scrolls the page by `delta` pixels; returns whether it moved. An
    /// open dropdown closes (it hangs from a control that moved).
    pub fn scroll_by(&mut self, delta: f32) -> bool {
        self.dropdown = None;
        self.font_picker = None;
        self.ai.picker = None;
        let next = (self.scroll + delta).clamp(0.0, self.max_scroll);
        if (next - self.scroll).abs() < 0.5 {
            return false;
        }
        self.scroll = next;
        true
    }
}

/// Drawing helpers shared by the settings pages and controls.
pub(crate) use crate::ui::widgets::Painter;

fn hit(hits: &mut Vec<HitRegion>, id: WidgetId, rect: Rect, cursor: CursorIcon) {
    hits.push(HitRegion {
        id,
        rect,
        cursor,
        tooltip: None,
        enabled: true,
    });
}

/// Draws the settings screen over `viewport`: the terminals' place, between
/// the side panels, as the Stats view (v0.19.0).
#[allow(clippy::too_many_arguments)]
pub fn render_settings(
    state: &mut SettingsState,
    ctx: &PageContext,
    ui_state: &UiState,
    theme: &Theme,
    viewport: Rect,
    scale: f32,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
    out: &mut UiDrawList,
    hits: &mut Vec<HitRegion>,
) {
    if viewport.w <= 0.0 || viewport.h <= 0.0 {
        state.content_rect = Rect::default();
        state.area = Rect::default();
        return;
    }
    state.area = viewport;
    out.finish_layer();
    let mut p = Painter::new(renderer, text_cache, out, theme, scale);
    let t = *p.tokens();
    let border = rgba(t.border, 1.0);
    let line_w = p.hairline();
    let fg = p.fg(1.0);
    let muted = rgba(t.text_muted, 1.0);
    p.rect(viewport, rgba(t.surface, 1.0), None, 0.0, viewport);
    let viewport = p.view_frame(viewport);
    state.area = viewport;

    // Header: title, search field, close button.
    let header = Rect::new(viewport.x, viewport.y, viewport.w, p.s(SETTINGS_HEADER_H));
    p.rect(
        Rect::new(header.x, header.bottom(), header.w, line_w),
        border,
        None,
        0.0,
        viewport,
    );
    let pad = p.s(SPACE[6]);
    let title = p.styled("Settings", TITLE, None);
    p.emit_centered_y(&title, header.x + pad, header.y, header.h, fg, header);

    let btn = p.s(metric_control_h());
    let close = Rect::new(
        header.right() - pad - btn,
        header.y + ((header.h - btn) * 0.5).floor(),
        btn,
        btn,
    );
    widgets::icon_button(
        &mut p,
        ui_state,
        hits,
        close,
        Icon::Close,
        WidgetId::SettingsButton(SettingsButton::Close),
        header,
    );
    if let Some(hit) = hits.last_mut() {
        hit.tooltip = Some("Close (Esc)".to_owned());
    }

    let search_h = p.s(metric_input_h());
    let search_w = p
        .s(SETTINGS_SEARCH_W)
        .min((close.x - header.x - title.width - pad * 3.0).max(0.0));
    if search_w > p.s(MIN_TEXT_W) {
        let search = Rect::new(
            (header.x + (header.w - search_w) * 0.5)
                .max(header.x + pad * 2.0 + title.width)
                .round(),
            header.y + ((header.h - search_h) * 0.5).floor(),
            search_w,
            search_h,
        );
        let focused = state.focus == Some(WidgetId::SettingsSearch);
        widgets::field_box(&mut p, search, focused, false, header);
        if focused && state.focus_visible {
            let r = p.s(design::radius_md());
            widgets::focus_ring(&mut p, search, r, header);
        }
        let icon_px = p.s(ICON_MD);
        let icon_slot = Rect::new(search.x + p.s(SPACE[3]), search.y, icon_px, search.h);
        p.icon(Icon::Search, icon_slot, icon_px, muted, search);
        let text_x = icon_slot.right() + p.s(SPACE[3]);
        let text_rect = Rect::new(
            text_x - p.s(SPACE[3]),
            search.y,
            (search.right() - text_x).max(0.0),
            search.h,
        );
        let edit = widgets::EditView {
            text: &state.search,
            cursor: state.search.len(),
            all_selected: false,
        };
        widgets::field_text(
            &mut p,
            text_rect,
            &state.search,
            focused.then_some(edit),
            "Search settings",
            UiFont::Sans,
            search,
        );
        hit(hits, WidgetId::SettingsSearch, search, CursorIcon::Text);
    }

    // Category column.
    let body_y = header.bottom() + line_w;
    let column = Rect::new(
        viewport.x,
        body_y,
        p.s(SETTINGS_CATEGORY_W).min(viewport.w * 0.4),
        (viewport.bottom() - body_y).max(0.0),
    );
    p.rect(
        Rect::new(column.right(), column.y, line_w, column.h),
        border,
        None,
        0.0,
        viewport,
    );
    let row_h = p.s(metric_row_h());
    let inset = p.s(SPACE[3]);
    // The column scrolls when the window is too short for every page.
    let step = row_h + p.s(SPACE[1]);
    let list_h = SettingsPage::shown(state.extensions).count() as f32 * step + p.s(SPACE[4]) * 2.0;
    state.nav_rect = column;
    state.nav_max_scroll = (list_h - column.h).max(0.0);
    state.nav_scroll = state.nav_scroll.clamp(0.0, state.nav_max_scroll);
    let mut y = column.y + p.s(SPACE[4]) - state.nav_scroll;
    for page in SettingsPage::shown(state.extensions) {
        let row = Rect::new(column.x + inset, y, column.w - inset * 2.0, row_h);
        let id = WidgetId::SettingsPage(page);
        let selected = state.page == page && state.search.is_empty();
        widgets::list_row(&mut p, ui_state, hits, row, selected, Some(id), column);
        let label_x = row.x + p.s(SPACE[4]);
        let label = p.styled(page.title(), BODY, Some(row.right() - label_x));
        let color = if selected { fg } else { muted };
        p.emit_centered_y(&label, label_x, row.y, row.h, color, column);
        y += row_h + p.s(SPACE[1]);
    }

    // Page content (scrollable).
    let content = Rect::new(
        column.right() + line_w,
        body_y,
        (viewport.right() - column.right() - line_w).max(0.0),
        (viewport.bottom() - body_y).max(0.0),
    );
    state.content_rect = content;
    let inner_w = p
        .s(SETTINGS_CONTENT_MAX_W)
        .min((content.w - pad * 2.0).max(0.0));
    // Centered in the page area, as the Stats view is (v0.19.0).
    let x0 = content.x + ((content.w - inner_w) * 0.5).floor().max(pad);
    let start_y = content.y + p.s(SPACE[6]) - state.scroll;
    let searching = !state.search.trim().is_empty();
    let title = if searching {
        "Search results".to_owned()
    } else {
        state.page.title().to_owned()
    };
    let heading = p.styled(&title, HEADING, Some(inner_w));
    p.emit(&heading, x0, start_y, fg, content);
    let page_y = start_y + heading.height + p.s(SPACE[5]);
    state.tracks.clear();
    let chosen = interact::value_at(&state.values, "external_editor.preferred").as_str();
    state.editor_label = ctx
        .editors
        .iter()
        .find(|e| Some(e.id.as_str()) == chosen)
        .map(|e| e.name.clone());
    let page_h = if searching {
        search::render(&mut p, ui_state, hits, state, x0, page_y, inner_w, content)
    } else {
        pages::render_page(
            &mut p,
            ui_state,
            hits,
            state,
            ctx,
            Rect::new(x0, page_y, inner_w, 0.0),
            content,
        )
    };
    let end_y = page_y + page_h;

    let content_h = end_y - start_y + p.s(SPACE[6]);
    state.max_scroll = (content_h - content.h).max(0.0);
    state.scroll = state.scroll.min(state.max_scroll);
    p.out.finish_layer();
    if let Some((dropdown, _)) = &mut state.dropdown {
        controls::draw_dropdown_menu(&mut p, ui_state, hits, dropdown, viewport);
    }
    if let (Some(picker), Some(fonts)) = (&mut state.font_picker, &state.fonts) {
        font_picker::draw_font_picker(&mut p, ui_state, hits, picker, fonts, viewport);
    }
    let models = state.ai.models.clone();
    if let Some(picker) = &mut state.ai.picker {
        ai_page::draw_model_picker(&mut p, ui_state, hits, picker, models.as_ref(), viewport);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_and_cycle_pages_reset_scroll() {
        let mut s = SettingsState::new(SettingsPage::Appearance, Instant::now(), Value::Null);
        s.max_scroll = 100.0;
        assert!(s.scroll_by(40.0));
        assert!(!s.select_page(SettingsPage::Appearance) || s.scroll == 0.0);
        assert_eq!(s.scroll, 0.0);
        assert!(s.cycle_page(-1));
        assert_eq!(s.page, SettingsPage::Advanced, "wraps to the last page");
        assert!(s.cycle_page(1));
        assert_eq!(s.page, SettingsPage::Appearance);
    }

    #[test]
    fn scroll_is_clamped() {
        let mut s = SettingsState::new(SettingsPage::Terminal, Instant::now(), Value::Null);
        s.max_scroll = 50.0;
        assert!(s.scroll_by(80.0));
        assert_eq!(s.scroll, 50.0);
        assert!(!s.scroll_by(10.0));
        assert!(s.scroll_by(-500.0));
        assert_eq!(s.scroll, 0.0);
    }
}
