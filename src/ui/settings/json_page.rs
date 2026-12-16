//! `config.json` page of the settings screen (SPEC 10): the file in an
//! `InputEditor` in document mode, JSON highlighting, live validation
//! (150 ms after the last key, by `settings-worker` with the reload rules),
//! diagnostics in the gutter and in a panel, explicit save (`Ctrl+S` /
//! `Cmd+S` or `Save`), and bars for unsaved changes and for a file changed
//! on disk.

use std::time::{Duration, Instant};

use winit::keyboard::{Key, NamedKey};

use crate::editor::InputEditor;
use crate::editor::render::{DocLayout, DocMark, render_document};
use crate::input::Mods;
#[allow(unused_imports)]
use crate::ui::design::*;
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};

use super::controls::{self, ButtonStyle};
use super::fields::SettingsPage;
use super::{
    Diagnostic, Outcome, Painter, SettingsAction, SettingsButton, SettingsState, Severity,
};

/// Quiet time after the last edit before the text is validated.
pub const VALIDATE_DEBOUNCE: Duration = Duration::from_millis(150);

/// Shown (unsaved) when `config.json` does not exist yet.
pub const EMPTY_DOCUMENT: &str = "{\n  \"version\": 1\n}\n";

/// Where the user wanted to go when the unsaved-changes bar appeared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaveIntent {
    Page(SettingsPage),
    Close,
}

pub struct JsonPage {
    pub editor: InputEditor,
    /// Text of `config.json` as last loaded or saved.
    pub saved_text: String,
    pub diagnostics: Vec<Diagnostic>,
    /// `config.json` changed on disk while this page had unsaved changes.
    pub disk_changed: bool,
    /// That new text on disk.
    pub disk_text: Option<String>,
    /// The file arrived from `settings-worker`.
    pub loaded: bool,
    /// Sequence of the last validation sent (older answers are ignored).
    pub seq: u64,
    /// When the text is due for validation.
    pub validate_at: Option<Instant>,
    pub scroll_x: f32,
    /// Scroll follows the cursor (off after a wheel scroll).
    pub follow: bool,
    pub layout: DocLayout,
    /// Unsaved-changes bar, and where to go after it.
    pub leave: Option<LeaveIntent>,
    pub dragging: bool,
}

impl std::fmt::Debug for JsonPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsonPage")
            .field("loaded", &self.loaded)
            .field("dirty", &self.dirty())
            .field("diagnostics", &self.diagnostics.len())
            .finish_non_exhaustive()
    }
}

impl Default for JsonPage {
    fn default() -> Self {
        Self::new()
    }
}

impl JsonPage {
    pub fn new() -> Self {
        Self {
            editor: InputEditor::new(),
            saved_text: String::new(),
            diagnostics: Vec::new(),
            disk_changed: false,
            disk_text: None,
            loaded: false,
            seq: 0,
            validate_at: None,
            scroll_x: 0.0,
            follow: true,
            layout: DocLayout::default(),
            leave: None,
            dragging: false,
        }
    }

    /// Unsaved changes.
    pub fn dirty(&self) -> bool {
        self.loaded && self.editor.text() != self.saved_text
    }

    /// Replaces the text (and what counts as saved), keeping the cursor
    /// line where possible.
    fn set_text(&mut self, text: &str, now: Instant) {
        let (line, col) = self.editor.cursor_line_col();
        let scroll = self.editor.scroll_line();
        let mut editor = InputEditor::new();
        editor.insert_str(text);
        editor.set_cursor_at_line_col(line, col, false);
        editor.set_scroll_line(scroll);
        self.editor = editor;
        self.saved_text = self.editor.text().to_owned();
        self.disk_changed = false;
        self.disk_text = None;
        self.validate_at = Some(now);
    }

    /// `config.json` as read by `settings-worker` (`None`: missing).
    pub fn disk_text_arrived(&mut self, text: Option<String>, now: Instant) {
        let text = text.unwrap_or_else(|| EMPTY_DOCUMENT.to_owned());
        if !self.loaded {
            self.loaded = true;
            self.set_text(&text, now);
            self.editor.set_cursor_at_line_col(0, 0, false);
            self.editor.set_scroll_line(0);
        } else if text == self.saved_text {
            // Unchanged (or our own save coming back).
        } else if !self.dirty() {
            self.set_text(&text, now);
        } else {
            self.disk_changed = true;
            self.disk_text = Some(text);
        }
    }

    /// `Reload`: take the text on disk, dropping the unsaved changes.
    pub fn reload_from_disk(&mut self, now: Instant) {
        if let Some(text) = self.disk_text.take() {
            self.set_text(&text, now);
        }
        self.disk_changed = false;
    }

    /// `Keep mine`: keep editing; saving will overwrite the file.
    pub fn keep_mine(&mut self) {
        if let Some(text) = self.disk_text.take() {
            self.saved_text = text;
        }
        self.disk_changed = false;
    }

    /// The text changed: validate it after the debounce.
    pub fn edited(&mut self, now: Instant) {
        self.validate_at = Some(now + VALIDATE_DEBOUNCE);
        self.follow = true;
    }

    /// The text to validate if its time has come, with a new `seq`.
    pub fn take_validation(&mut self, now: Instant) -> Option<(u64, String)> {
        if self.validate_at? > now {
            return None;
        }
        self.validate_at = None;
        self.seq += 1;
        Some((self.seq, self.editor.text().to_owned()))
    }

    /// Diagnostics of validation `seq` (ignored unless it is the last one).
    pub fn validated(&mut self, seq: u64, diagnostics: Vec<Diagnostic>) -> bool {
        if seq != self.seq {
            return false;
        }
        self.diagnostics = diagnostics;
        true
    }

    /// Whether the text can be saved: a syntax error refuses (warnings are
    /// fine, as in the reload).
    pub fn check_save(&self) -> Result<(), String> {
        match serde_json::from_str::<serde_json::Value>(self.editor.text()) {
            Ok(_) => Ok(()),
            Err(err) => Err(format!(
                "config.json not saved: syntax error at line {}, column {}",
                err.line(),
                err.column()
            )),
        }
    }

    /// Saves (when the syntax allows). Returns the action for `App`.
    pub fn save(&mut self, now: Instant) -> SettingsAction {
        match self.check_save() {
            Ok(()) => {
                let text = self.editor.text().to_owned();
                self.saved_text = text.clone();
                self.disk_changed = false;
                self.disk_text = None;
                self.validate_at = Some(now);
                SettingsAction::SaveConfig(text)
            }
            Err(message) => SettingsAction::Toast {
                message,
                error: true,
            },
        }
    }

    /// Clipboard text arrived for this page.
    pub fn paste(&mut self, text: &str, now: Instant) {
        self.editor.paste(text);
        self.edited(now);
    }

    /// Moves the cursor to the start of `line` (diagnostic panel).
    pub fn go_to_line(&mut self, line: usize) {
        self.editor.set_cursor_at_line_col(line, 0, false);
        self.follow = true;
    }

    /// Click (`drag = false`) or drag in the text at `(x, y)`.
    pub fn pointer(&mut self, x: f32, y: f32, drag: bool, shift: bool) {
        let (line, col) = self.layout.hit(x, y, self.scroll_x);
        self.editor.set_cursor_at_line_col(line, col, drag || shift);
        self.follow = true;
    }

    /// Wheel over the text: `lines` down (negative up), or sideways.
    pub fn wheel(&mut self, lines: isize, horizontal: bool) {
        self.follow = false;
        if horizontal {
            self.scroll_x = (self.scroll_x + lines as f32 * self.layout.cell_w * 4.0).max(0.0);
        } else {
            let next = (self.editor.scroll_line() as isize + lines).max(0) as usize;
            self.editor.set_scroll_line(next);
        }
    }

    /// A key on the page. Returns `None` when the key is not the editor's
    /// (`Esc`, `Ctrl+Tab`: the screen handles them).
    pub fn key(
        &mut self,
        key: &Key,
        text: Option<&str>,
        mods: Mods,
        now: Instant,
    ) -> Option<PageKey> {
        let mac = cfg!(target_os = "macos");
        let cmd = if mac {
            mods.super_key() && !mods.ctrl() && !mods.alt()
        } else {
            mods.ctrl() && !mods.alt() && !mods.super_key()
        };
        let word = if mac {
            mods.alt() && !mods.ctrl() && !mods.super_key()
        } else {
            mods.ctrl() && !mods.alt() && !mods.super_key()
        };
        let shift = mods.shift();
        let ed = &mut self.editor;
        let mut changed = false;
        if cmd && let Key::Character(c) = key {
            match c.to_ascii_lowercase().as_str() {
                "s" => return Some(PageKey::Save),
                "a" => ed.select_all(),
                "c" => return Some(PageKey::Copy(ed.copy()?)),
                "x" => {
                    let cut = ed.cut()?;
                    self.edited(now);
                    return Some(PageKey::Copy(cut));
                }
                "v" => return Some(PageKey::Paste),
                "z" => changed = if shift { ed.redo() } else { ed.undo() },
                "y" if !mac => changed = ed.redo(),
                _ => return Some(PageKey::Redraw),
            }
            if changed {
                self.edited(now);
            }
            self.follow = true;
            return Some(PageKey::Redraw);
        }
        let page = self.layout.visible_lines.max(1);
        match key {
            Key::Named(NamedKey::Escape) => return None,
            Key::Named(NamedKey::Tab) if mods.ctrl() => return None,
            Key::Named(NamedKey::Enter) => {
                // Keep the indentation; one level more after `{` or `[`.
                let (line, _) = ed.cursor_line_col();
                let (start, _) = ed.line_byte_bounds(line);
                let before = &ed.text()[start..ed.cursor()];
                let mut indent: String = before.chars().take_while(|c| *c == ' ').collect();
                if before.trim_end().ends_with(['{', '[']) {
                    indent.push_str("  ");
                }
                ed.insert_str(&format!("\n{indent}"));
                changed = true;
            }
            Key::Named(NamedKey::Tab) => {
                ed.insert_str("  ");
                changed = true;
            }
            Key::Named(NamedKey::Backspace) => {
                changed = if word {
                    ed.delete_word_backward()
                } else {
                    ed.backspace()
                }
            }
            Key::Named(NamedKey::Delete) => {
                changed = if word {
                    ed.delete_word_forward()
                } else {
                    ed.delete_forward()
                }
            }
            Key::Named(NamedKey::ArrowLeft) if word => ed.move_word_left(shift),
            Key::Named(NamedKey::ArrowLeft) => ed.move_left(shift),
            Key::Named(NamedKey::ArrowRight) if word => ed.move_word_right(shift),
            Key::Named(NamedKey::ArrowRight) => ed.move_right(shift),
            Key::Named(NamedKey::ArrowUp) => {
                ed.move_up(shift);
            }
            Key::Named(NamedKey::ArrowDown) => {
                ed.move_down(shift);
            }
            Key::Named(NamedKey::Home) if mods.ctrl() || mods.super_key() => {
                ed.set_cursor_at_line_col(0, 0, shift);
            }
            Key::Named(NamedKey::End) if mods.ctrl() || mods.super_key() => {
                ed.set_cursor_at_line_col(usize::MAX, usize::MAX, shift);
            }
            Key::Named(NamedKey::Home) => ed.move_home(shift),
            Key::Named(NamedKey::End) => ed.move_end(shift),
            Key::Named(NamedKey::PageUp) => {
                for _ in 0..page {
                    ed.move_up(shift);
                }
            }
            Key::Named(NamedKey::PageDown) => {
                for _ in 0..page {
                    ed.move_down(shift);
                }
            }
            _ => match text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control)) {
                Some(t) if !mods.ctrl() && !mods.super_key() => {
                    ed.insert_str(t);
                    changed = true;
                }
                _ => return Some(PageKey::Redraw),
            },
        }
        if changed {
            self.edited(now);
        }
        self.follow = true;
        Some(PageKey::Redraw)
    }
}

/// What a page key asks for besides a redraw.
#[derive(Debug, Clone, PartialEq)]
pub enum PageKey {
    Redraw,
    Save,
    Copy(String),
    Paste,
}

impl SettingsState {
    /// Whether the screen may leave the config.json page (`intent`) now.
    /// With unsaved changes the bar asks first and this returns `false`.
    pub fn request_leave(&mut self, intent: LeaveIntent) -> bool {
        match &mut self.json {
            Some(json)
                if self.page == SettingsPage::ConfigJson
                    && self.search.trim().is_empty()
                    && json.dirty() =>
            {
                json.leave = Some(intent);
                false
            }
            _ => true,
        }
    }

    /// The page asks to go to `page` (category click, `Ctrl+Tab`).
    pub fn go_to(&mut self, page: SettingsPage) -> bool {
        if page != self.page && !self.request_leave(LeaveIntent::Page(page)) {
            return true; // the bar changed: redraw
        }
        self.select_page(page)
    }

    /// Bar and `Save` buttons of the page.
    pub fn json_button(&mut self, button: SettingsButton, now: Instant, out: &mut Outcome) {
        out.redraw = true;
        let Some(json) = &mut self.json else {
            return;
        };
        let mut go = None;
        match button {
            SettingsButton::JsonSave => {
                let action = json.save(now);
                if matches!(action, SettingsAction::SaveConfig(_)) {
                    go = json.leave.take();
                }
                out.actions.push(action);
            }
            SettingsButton::JsonDiscard => {
                let saved = json.saved_text.clone();
                json.set_text(&saved, now);
                go = json.leave.take();
            }
            SettingsButton::JsonCancel => json.leave = None,
            SettingsButton::JsonReload => json.reload_from_disk(now),
            SettingsButton::JsonKeepMine => json.keep_mine(),
            _ => {}
        }
        if let Some(intent) = go {
            self.leave_to(intent, out);
        }
    }

    fn leave_to(&mut self, intent: LeaveIntent, out: &mut Outcome) {
        match intent {
            LeaveIntent::Page(page) => {
                self.select_page(page);
            }
            LeaveIntent::Close => out.actions.push(SettingsAction::Close),
        }
    }
}

// ---------------------------------------------------------------------------
// Drawing

/// A bar with a message and buttons. Returns its height.
#[allow(clippy::too_many_arguments)]
fn bar(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    x: f32,
    y: f32,
    w: f32,
    message: &str,
    color: [f32; 4],
    buttons: &[(&str, SettingsButton, ButtonStyle)],
    clip: Rect,
) -> f32 {
    let theme = p.theme;
    let ch = controls::control_height(p);
    let pad = p.s(SPACE[3]);
    let h = ch + pad * 2.0;
    let r = p.s(radius_md());
    p.rect(
        Rect::new(x, y, w, h),
        rgba(theme.ui.surface_elevated, 1.0),
        Some(color),
        r,
        clip,
    );
    let t = p.styled(message, BODY_MEDIUM, Some(w * 0.5));
    p.emit(
        &t,
        x + pad + p.s(SPACE[2]),
        y + ((h - t.height) * 0.5).floor(),
        color,
        clip,
    );
    let mut bx = x + w - pad;
    for (label, button, style) in buttons.iter().rev() {
        let tw = p.styled(label, BODY_MEDIUM, None).width + p.s(SPACE[6]);
        bx -= tw.ceil();
        controls::draw_button(
            p,
            ui,
            hits,
            bx,
            y + pad,
            label,
            None,
            *style,
            WidgetId::SettingsButton(*button),
            clip,
        );
        bx -= p.s(SPACE[3]);
    }
    h
}

/// Draws the page in the rest of the content area. Returns the height used
/// (the page never scrolls: the editor scrolls inside).
#[allow(clippy::too_many_arguments)]
pub fn render(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &mut SettingsState,
    x: f32,
    y0: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    let theme = p.theme;
    let bottom = clip.bottom() - p.s(SPACE[5]);
    let Some(json) = &mut state.json else {
        return 0.0;
    };
    let mut y = y0;
    if !json.loaded {
        let t = p.styled("Loading config.json…", BODY, None);
        p.emit(&t, x, y, rgba(theme.ui.text_muted, 1.0), clip);
        return t.height;
    }

    // Status line: unsaved marker, problems, `Save`.
    let ch = controls::control_height(p);
    let errors = json
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
    let warnings = json.diagnostics.len() - errors;
    let mut status = if json.dirty() {
        "● Unsaved changes".to_owned()
    } else {
        "Saved".to_owned()
    };
    if errors + warnings > 0 {
        status.push_str(&format!(" · {errors} errors, {warnings} warnings"));
    }
    let status_color = if errors > 0 {
        rgba(theme.ui.error, 1.0)
    } else if json.dirty() {
        rgba(theme.foreground, 1.0)
    } else {
        rgba(theme.ui.text_muted, 1.0)
    };
    let t = p.styled(&status, BODY_MEDIUM, Some(w * 0.6));
    p.emit(
        &t,
        x,
        y + ((ch - t.height) * 0.5).floor(),
        status_color,
        clip,
    );
    let save_label = if cfg!(target_os = "macos") {
        "Save (⌘S)"
    } else {
        "Save (Ctrl+S)"
    };
    let sw = p.styled(save_label, BODY_MEDIUM, None).width + p.s(SPACE[6]);
    controls::draw_button(
        p,
        ui,
        hits,
        x + w - sw.ceil(),
        y,
        save_label,
        None,
        if json.dirty() {
            ButtonStyle::Primary
        } else {
            ButtonStyle::Normal
        },
        WidgetId::SettingsButton(SettingsButton::JsonSave),
        clip,
    );
    y += ch + p.s(SPACE[4]);

    if json.leave.is_some() {
        y += bar(
            p,
            ui,
            hits,
            x,
            y,
            w,
            "config.json has unsaved changes",
            rgba(theme.ui.warning, 1.0),
            &[
                ("Save", SettingsButton::JsonSave, ButtonStyle::Primary),
                ("Discard", SettingsButton::JsonDiscard, ButtonStyle::Danger),
                ("Cancel", SettingsButton::JsonCancel, ButtonStyle::Normal),
            ],
            clip,
        ) + p.s(SPACE[3]);
    }
    if json.disk_changed {
        y += bar(
            p,
            ui,
            hits,
            x,
            y,
            w,
            "config.json changed on disk",
            rgba(theme.ui.warning, 1.0),
            &[
                ("Reload", SettingsButton::JsonReload, ButtonStyle::Normal),
                (
                    "Keep mine",
                    SettingsButton::JsonKeepMine,
                    ButtonStyle::Normal,
                ),
            ],
            clip,
        ) + p.s(SPACE[3]);
    }

    // Diagnostics panel height (up to 5 rows), then the editor fills the rest.
    let row_h = p.s(SPACE[6]);
    let panel_rows = json.diagnostics.len().min(5);
    let panel_h = if panel_rows > 0 {
        row_h * panel_rows as f32 + p.s(SPACE[4])
    } else {
        0.0
    };
    let editor_h = (bottom - y - panel_h).max(p.s(JSON_EDITOR_MIN_H));
    let area = Rect::new(x, y, w, editor_h);
    let marks: Vec<DocMark> = json
        .diagnostics
        .iter()
        .map(|d| DocMark {
            line: d.line,
            error: d.severity == Severity::Error,
        })
        .collect();
    let r = p.s(radius_md());
    p.rect(area, [0.0; 4], Some(rgba(theme.ui.border, 1.0)), r, clip);
    p.out.finish_layer();
    let follow = json.follow;
    let focused = state.edit.is_none() && state.focus.is_none();
    let Some(json) = &mut state.json else {
        return 0.0;
    };
    json.layout = render_document(
        &mut json.editor,
        &mut json.scroll_x,
        follow,
        &marks,
        focused,
        area.intersect(clip),
        theme,
        p.scale,
        &mut *p.renderer,
        &mut *p.text_cache,
        &mut *p.out,
        hits,
    );
    p.out.finish_layer();
    y += editor_h + p.s(SPACE[3]);

    if panel_rows > 0 {
        let panel = Rect::new(x, y, w, panel_h - p.s(SPACE[2]));
        p.rect(
            panel,
            rgba(theme.ui.surface_elevated, 1.0),
            Some(rgba(theme.ui.border, 1.0)),
            r,
            clip,
        );
        for (i, d) in json.diagnostics.iter().take(5).enumerate() {
            let row = Rect::new(
                panel.x + p.s(SPACE[3]),
                panel.y + p.s(SPACE[3]) + i as f32 * row_h,
                panel.w - p.s(SPACE[4]),
                row_h,
            );
            let id = WidgetId::JsonDiagnostic(i);
            if ui.hovered == Some(id) {
                let rr = p.s(radius_md());
                p.rect(row, rgba(theme.foreground, 0.06), None, rr, clip);
            }
            let color = if d.severity == Severity::Error {
                rgba(theme.ui.error, 1.0)
            } else {
                rgba(theme.ui.warning, 1.0)
            };
            let text = format!("Ln {}: {}", d.line + 1, d.message);
            let t = p.styled(&text, CAPTION, Some(row.w - p.s(SPACE[4])));
            p.emit(
                &t,
                row.x + p.s(SPACE[3]),
                row.y + ((row_h - t.height) * 0.5).floor(),
                color,
                clip,
            );
            hits.push(HitRegion {
                id,
                rect: row,
                cursor: winit::window::CursorIcon::Pointer,
                tooltip: None,
                enabled: true,
            });
        }
        y += panel_h;
    }
    (y - y0).min(bottom - y0 + p.s(SPACE[5]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(text: &str) -> JsonPage {
        let mut page = JsonPage::new();
        page.disk_text_arrived(Some(text.to_owned()), Instant::now());
        page
    }

    #[test]
    fn save_is_refused_with_a_syntax_error_and_allowed_with_warnings() {
        let mut page = loaded("{ \"version\": 1 }\n");
        page.editor.insert_str(",,");
        assert!(page.dirty());
        assert!(matches!(
            page.save(Instant::now()),
            SettingsAction::Toast { error: true, .. }
        ));
        assert!(page.dirty(), "nothing saved");

        let mut page = loaded("{ \"font\": { \"size\": 500 } }\n");
        page.editor.set_cursor_at_line_col(0, 0, false);
        page.editor.insert_str(" ");
        assert!(matches!(
            page.save(Instant::now()),
            SettingsAction::SaveConfig(_)
        ));
        assert!(!page.dirty());
    }

    #[test]
    fn disk_changes_reload_a_clean_page_and_ask_on_a_dirty_one() {
        let now = Instant::now();
        let mut page = loaded("{}\n");
        page.disk_text_arrived(Some("{ \"theme\": \"Nord\" }\n".into()), now);
        assert_eq!(page.editor.text(), "{ \"theme\": \"Nord\" }\n");
        assert!(!page.disk_changed);

        page.editor.insert_str(" ");
        page.disk_text_arrived(Some("{ \"padding\": 8 }\n".into()), now);
        assert!(page.disk_changed, "dirty: the bar asks");
        assert!(page.editor.text().contains("Nord"), "the draft is kept");
        page.keep_mine();
        assert!(page.dirty() && !page.disk_changed);

        page.disk_text_arrived(Some("{ \"padding\": 9 }\n".into()), now);
        page.reload_from_disk(now);
        assert_eq!(page.editor.text(), "{ \"padding\": 9 }\n");
        assert!(!page.dirty());
    }

    #[test]
    fn validation_is_debounced_and_old_answers_are_ignored() {
        let mut page = loaded("{}\n");
        let t0 = Instant::now();
        assert!(page.take_validation(t0).is_some(), "validated on load");
        page.edited(t0);
        assert!(
            page.take_validation(t0 + Duration::from_millis(149))
                .is_none()
        );
        let (seq, _) = page.take_validation(t0 + VALIDATE_DEBOUNCE).unwrap();
        assert!(!page.validated(seq - 1, vec![]), "stale");
        let diag = Diagnostic {
            line: 0,
            col: 0,
            severity: Severity::Warning,
            message: "x".into(),
        };
        assert!(page.validated(seq, vec![diag]));
        assert_eq!(page.diagnostics.len(), 1);
    }

    #[test]
    fn missing_file_shows_the_minimal_document() {
        let mut page = JsonPage::new();
        page.disk_text_arrived(None, Instant::now());
        assert_eq!(page.editor.text(), EMPTY_DOCUMENT);
        assert!(!page.dirty());
    }

    #[test]
    fn enter_keeps_and_increases_indentation() {
        let mut page = loaded("{\n  \"a\": {");
        page.editor.set_cursor_at_line_col(1, usize::MAX, false);
        page.key(
            &Key::Named(NamedKey::Enter),
            None,
            Mods::default(),
            Instant::now(),
        );
        assert_eq!(page.editor.text(), "{\n  \"a\": {\n    ");
        let ctrl_s = Mods {
            lctrl: !cfg!(target_os = "macos"),
            lsuper: cfg!(target_os = "macos"),
            ..Mods::default()
        };
        assert_eq!(
            page.key(
                &Key::Character("s".into()),
                Some("s"),
                ctrl_s,
                Instant::now()
            ),
            Some(PageKey::Save)
        );
        assert_eq!(
            page.key(
                &Key::Named(NamedKey::Escape),
                None,
                Mods::default(),
                Instant::now()
            ),
            None
        );
    }
}
