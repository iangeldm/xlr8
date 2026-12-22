//! The OpenRouter part of Settings › Source Control (SPEC 17): the API key
//! (masked field with Save and Remove; where the key comes from), the model
//! picker (fuzzy search over OpenRouter's list, or a typed id) and «Test».
//!
//! The key never goes through `config.json`: Save hands it to `ai-worker`,
//! which writes it to the OS keyring.

use std::sync::Arc;

use winit::window::CursorIcon;

use crate::ai::models::{self, ModelInfo};
use crate::ai::secret::{KeySource, KeyStatus};
use crate::ui::layout::{Rect, rgba};
use crate::ui::palette::FuzzyQuery;
use crate::ui::state::{HitRegion, UiState, WidgetId};

use super::controls::{self, ButtonStyle, ControlPart, FORM_BASE, LineEdit, part};
use super::{Painter, SettingsButton, SettingsState};
#[allow(unused_imports)]
use crate::ui::design::*;

/// The masked API key field.
pub const KEY_FIELD: u16 = FORM_BASE + 0x40;
/// Rows of the model picker.
const VISIBLE_ROWS: usize = 10;

pub fn owns(id: u16) -> bool {
    id == KEY_FIELD
}

/// What the Settings screen knows about OpenRouter (in memory only).
#[derive(Debug, Default, Clone)]
pub struct AiSettings {
    /// `None` until `ai-worker` answers.
    pub key_status: Option<KeyStatus>,
    /// The last save/remove error.
    pub key_error: Option<String>,
    /// The key typed and not saved yet (never in `values`).
    pub key_draft: String,
    /// The model list (`Err`: why it could not be loaded).
    pub models: Option<Result<Arc<Vec<ModelInfo>>, String>>,
    pub picker: Option<ModelPicker>,
    pub testing: bool,
    /// The last «Test»: the model that answered, or the error.
    pub test: Option<Result<String, String>>,
}

/// A row of the model picker.
#[derive(Debug, Clone, PartialEq)]
pub enum ModelRow {
    /// The filter text as an id (not in the list).
    Typed(String),
    /// An index into the model list.
    Model(usize),
}

/// The open model picker (anchored to the `ai.model` field).
#[derive(Debug, Clone, PartialEq)]
pub struct ModelPicker {
    /// `FIELDS` index of `ai.model`.
    pub field: u16,
    pub filter: LineEdit,
    pub highlighted: usize,
    pub first: usize,
    pub anchor: Rect,
    pub rect: Rect,
}

impl ModelPicker {
    pub fn new(field: u16, anchor: Rect) -> Self {
        Self {
            field,
            filter: LineEdit {
                text: String::new(),
                cursor: 0,
                all_selected: false,
            },
            highlighted: 0,
            first: 0,
            anchor,
            rect: Rect::default(),
        }
    }

    /// The rows for the filter: the typed text as an id first (when it is
    /// not exactly a listed id, and chat serves it), then the models best
    /// match first.
    pub fn rows(&self, list: &[ModelInfo]) -> Vec<ModelRow> {
        let typed = self.filter.text.trim();
        let query = FuzzyQuery::new(typed);
        let mut buf = Vec::new();
        let mut scored: Vec<(i32, usize)> = list
            .iter()
            .enumerate()
            .filter_map(|(i, m)| {
                let by_id = query.score(&m.id, &mut buf);
                let by_name = query.score(&m.name, &mut buf);
                by_id.max(by_name).map(|s| (s, i))
            })
            .collect();
        scored.sort_by_key(|&(s, i)| (-s, i));
        let mut rows = Vec::new();
        if !typed.is_empty() && models::is_chat_model(typed) && !list.iter().any(|m| m.id == typed)
        {
            rows.push(ModelRow::Typed(typed.to_owned()));
        }
        rows.extend(scored.into_iter().map(|(_, i)| ModelRow::Model(i)));
        rows
    }

    pub fn filter_changed(&mut self, n: usize) {
        // The typed id is first; the best model is right after it.
        self.highlighted = usize::from(n > 1 && !self.filter.text.trim().is_empty());
        self.first = 0;
    }

    pub fn move_by(&mut self, delta: isize, n: usize) {
        if n == 0 {
            self.highlighted = 0;
            return;
        }
        self.highlighted = (self.highlighted as isize + delta).clamp(0, n as isize - 1) as usize;
        if self.highlighted < self.first {
            self.first = self.highlighted;
        } else if self.highlighted >= self.first + VISIBLE_ROWS {
            self.first = self.highlighted + 1 - VISIBLE_ROWS;
        }
    }

    pub fn scroll(&mut self, rows: isize, n: usize) -> bool {
        let max_first = n.saturating_sub(VISIBLE_ROWS);
        let next = (self.first as isize + rows).clamp(0, max_first as isize) as usize;
        let moved = next != self.first;
        self.first = next;
        moved
    }
}

/// The id a picker row stands for.
pub fn row_id(row: &ModelRow, models: &[ModelInfo]) -> Option<String> {
    match row {
        ModelRow::Typed(id) => Some(id.clone()),
        ModelRow::Model(i) => models.get(*i).map(|m| m.id.clone()),
    }
}

/// `128k ctx · $0.15 / $0.60 per M` (`free` when both prices are 0).
pub fn model_detail(m: &ModelInfo) -> String {
    let ctx = if m.context_length >= 1000 {
        format!("{}k ctx", m.context_length / 1000)
    } else {
        format!("{} ctx", m.context_length)
    };
    if m.prompt_per_mtok == 0.0 && m.completion_per_mtok == 0.0 {
        format!("{ctx} \u{b7} free")
    } else {
        format!(
            "{ctx} \u{b7} ${:.2} / ${:.2} per M",
            m.prompt_per_mtok, m.completion_per_mtok
        )
    }
}

/// The text of the key status line.
pub fn status_text(status: Option<&KeyStatus>) -> String {
    match status {
        None => "Checking the keyring\u{2026}".to_owned(),
        Some(KeyStatus::Set(source)) => {
            let place = match source {
                KeySource::Keyring => "saved in the OS keyring",
                KeySource::Environment => "OPENROUTER_API_KEY",
            };
            format!("Key: {} ({place})", source.label())
        }
        Some(KeyStatus::Missing) => {
            "No key: paste one and Save, or set OPENROUTER_API_KEY".to_owned()
        }
        Some(KeyStatus::NoKeyring { env: true }) => {
            "No keyring here; using OPENROUTER_API_KEY from the environment".to_owned()
        }
        Some(KeyStatus::NoKeyring { env: false }) => {
            "No keyring available here: set OPENROUTER_API_KEY instead".to_owned()
        }
    }
}

/// The key field, its buttons and status, then «Test» and its result.
/// Drawn between `ai.model` and the rest of the AI fields. Returns the
/// height used.
#[allow(clippy::too_many_arguments)]
pub fn render_key_block(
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
    let ai = &state.ai;
    let mut y = y0;
    if let Some((text, base)) = models::batch_notice(state.ai_model()) {
        let shaped = p.styled(&text, CAPTION, Some(w));
        p.emit(&shaped, x, y, rgba(t.warning, 1.0), clip);
        y += shaped.height + p.s(SPACE[2]);
        let r = controls::draw_button(
            p,
            ui,
            hits,
            x,
            y,
            &format!("Use {base}"),
            None,
            ButtonStyle::Normal,
            WidgetId::SettingsButton(SettingsButton::AiUseChatModel),
            clip,
        );
        y = r.bottom() + p.s(SPACE[4]);
    }
    let label = p.styled("OpenRouter API key", LABEL_STRONG, Some(w));
    p.emit(&label, x, y, p.fg(1.0), clip);
    y += label.height + p.s(SPACE[2]);
    // Masked field: bullets for every character typed.
    let field_w = (w * 0.6).max(p.s(160.0)).min(w);
    let field = Rect::new(x, y, field_w, p.s(metric_control_h()));
    let edit = state
        .edit
        .as_ref()
        .filter(|(e, _)| *e == WidgetId::SettingsField(KEY_FIELD))
        .map(|(_, e)| e);
    let masked = |s: &str| "\u{2022}".repeat(s.chars().count());
    let masked_edit = edit.map(|e| LineEdit {
        text: masked(&e.text),
        cursor: masked(&e.text[..e.cursor]).len(),
        all_selected: e.all_selected,
    });
    let shown = masked(&ai.key_draft);
    controls::draw_text_field(
        p,
        hits,
        field,
        &shown,
        masked_edit.as_ref(),
        "sk-or-\u{2026}",
        false,
        WidgetId::SettingsField(KEY_FIELD),
        clip,
    );
    let mut bx = field.right() + p.s(SPACE[3]);
    for (text, button) in [
        ("Save", SettingsButton::AiKeySave),
        ("Remove", SettingsButton::AiKeyRemove),
    ] {
        let r = controls::draw_button(
            p,
            ui,
            hits,
            bx,
            y,
            text,
            None,
            ButtonStyle::Normal,
            WidgetId::SettingsButton(button),
            clip,
        );
        bx = r.right() + p.s(SPACE[2]);
    }
    y += field.h + p.s(SPACE[2]);
    let status = status_text(ai.key_status.as_ref());
    let shaped = p.styled(&status, CAPTION, Some(w));
    p.emit(&shaped, x, y, rgba(t.text_muted, 1.0), clip);
    y += shaped.height;
    if let Some(err) = &ai.key_error {
        let shaped = p.styled(&format!("Keyring error: {err}"), CAPTION, Some(w));
        p.emit(&shaped, x, y, rgba(t.error, 1.0), clip);
        y += shaped.height;
    }
    y += p.s(SPACE[3]);

    // «Test»: a minimal request with the key and the model.
    let r = controls::draw_button(
        p,
        ui,
        hits,
        x,
        y,
        if ai.testing {
            "Testing\u{2026}"
        } else {
            "Test"
        },
        None,
        ButtonStyle::Normal,
        WidgetId::SettingsButton(SettingsButton::AiTest),
        clip,
    );
    let note = match &ai.test {
        Some(Ok(model)) => Some((format!("OK: {model} answered"), t.success)),
        Some(Err(err)) => Some((err.clone(), t.error)),
        None => None,
    };
    if let Some((text, color)) = note {
        let tx = r.right() + p.s(SPACE[3]);
        let shaped = p.styled(&text, CAPTION, Some((x + w - tx).max(0.0)));
        p.emit_centered_y(&shaped, tx, r.y, r.h, rgba(color, 1.0), clip);
    }
    y = r.bottom() + p.s(SPACE[2]);
    let privacy = p.styled(
        "Generating a message sends the diff to OpenRouter and the model's provider. Files that look like secrets (.env, keys) are sent by name only.",
        CAPTION,
        Some(w),
    );
    p.emit(&privacy, x, y, rgba(t.text_muted, 1.0), clip);
    y += privacy.height;
    y - y0
}

/// Draws the open model picker on top of the page.
pub fn draw_model_picker(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    picker: &mut ModelPicker,
    list_state: Option<&Result<Arc<Vec<ModelInfo>>, String>>,
    bounds: Rect,
) {
    let theme = p.theme;
    p.out.finish_layer();
    let list: &[ModelInfo] = match list_state {
        Some(Ok(m)) => m,
        _ => &[],
    };
    let rows = picker.rows(list);
    let pad = p.s(SPACE[3]);
    let filter_h = p.s(metric_input_h());
    let row_h = p.s(metric_row_h());
    let notice = models::batch_notice(&picker.filter.text)
        .filter(|_| rows.is_empty())
        .map(|(text, _)| text);
    // The notice takes two lines.
    let min_rows = if notice.is_some() { 2 } else { 1 };
    let shown = rows.len().clamp(min_rows, VISIBLE_ROWS);
    let w = picker.anchor.w.max(p.s(420.0)).min(bounds.w);
    let h = pad * 3.0 + filter_h + row_h * shown as f32;
    let below = picker.anchor.bottom() + p.s(SPACE[2]);
    let y = if below + h <= bounds.bottom() {
        below
    } else {
        (picker.anchor.y - p.s(SPACE[2]) - h).max(bounds.y)
    };
    let x = (picker.anchor.right() - w).max(bounds.x);
    let popup = Rect::new(x, y, w, h);
    picker.rect = popup;
    let style = p.design.elevation(Elevation::Floating);
    p.surface(popup, &style, p.s(radius_lg()), bounds);
    hits.push(HitRegion {
        id: part(picker.field, ControlPart::Filter),
        rect: popup,
        cursor: CursorIcon::Default,
        tooltip: None,
        enabled: true,
    });
    let filter = Rect::new(popup.x + pad, popup.y + pad, popup.w - pad * 2.0, filter_h);
    p.rect(
        filter,
        rgba(p.tokens().fill, 1.0),
        Some(rgba(theme.ui.accent, 1.0)),
        p.s(radius_md()),
        popup,
    );
    let inner_x = filter.x + p.s(SPACE[3]);
    let (label, color) = if picker.filter.text.is_empty() {
        (
            "Search models, or type an id",
            rgba(theme.ui.text_muted, 1.0),
        )
    } else {
        (picker.filter.text.as_str(), rgba(theme.foreground, 1.0))
    };
    let t = p.styled(label, BODY, Some(filter.w - p.s(SPACE[5])));
    let ty = filter.y + ((filter.h - t.height) * 0.5).floor();
    p.emit(&t, inner_x, ty, color, filter);
    let caret_x = if picker.filter.text.is_empty() {
        0.0
    } else {
        p.styled(&picker.filter.text[..picker.filter.cursor], BODY, None)
            .width
    };
    p.rect(
        Rect::new(
            inner_x + caret_x,
            ty,
            p.s(BORDER_HAIRLINE).max(1.0),
            t.height,
        ),
        rgba(theme.cursor, 1.0),
        None,
        0.0,
        filter,
    );
    let area = Rect::new(
        popup.x + pad,
        filter.bottom() + pad,
        popup.w - pad * 2.0,
        row_h * shown as f32,
    );
    if rows.is_empty() {
        let text = match list_state {
            _ if notice.is_some() => notice.unwrap_or_default(),
            None => "Loading the model list\u{2026}".to_owned(),
            Some(Err(err)) => format!("Cannot load the list ({err}); type an id"),
            Some(Ok(_)) => "No model matches".to_owned(),
        };
        let t = p.styled(&text, BODY, Some(area.w));
        p.emit(
            &t,
            area.x + p.s(SPACE[3]),
            area.y + ((row_h - t.height) * 0.5).floor(),
            rgba(theme.ui.text_muted, 1.0),
            area,
        );
    }
    for (vis, i) in (picker.first..rows.len()).take(shown).enumerate() {
        let rect = Rect::new(area.x, area.y + vis as f32 * row_h, area.w, row_h);
        let id = part(picker.field, ControlPart::Option(i as u16));
        if i == picker.highlighted || ui.hovered == Some(id) {
            p.rect(
                rect,
                rgba(theme.ui.accent, 0.18),
                None,
                p.s(radius_md()),
                area,
            );
        }
        let (title, detail) = match &rows[i] {
            ModelRow::Typed(id) => (format!("Use \u{201c}{id}\u{201d}"), "typed id".to_owned()),
            ModelRow::Model(m) => {
                let m = &list[*m];
                (format!("{}  {}", m.name, m.id), model_detail(m))
            }
        };
        let d = p.styled(&detail, CAPTION, Some(rect.w * 0.45));
        let dx = rect.right() - p.s(SPACE[3]) - d.width;
        p.emit(
            &d,
            dx,
            rect.y + ((rect.h - d.height) * 0.5).floor(),
            rgba(theme.ui.text_muted, 1.0),
            area,
        );
        let tt = p.styled(&title, BODY, Some((dx - rect.x - p.s(SPACE[5])).max(0.0)));
        p.emit(
            &tt,
            rect.x + p.s(SPACE[3]),
            rect.y + ((rect.h - tt.height) * 0.5).floor(),
            rgba(theme.foreground, 1.0),
            area,
        );
        hits.push(HitRegion {
            id,
            rect,
            cursor: CursorIcon::Pointer,
            tooltip: None,
            enabled: true,
        });
    }
    p.out.finish_layer();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn models() -> Vec<ModelInfo> {
        let m = |id: &str, name: &str| ModelInfo {
            id: id.to_owned(),
            name: name.to_owned(),
            context_length: 128_000,
            prompt_per_mtok: 0.15,
            completion_per_mtok: 0.6,
        };
        vec![
            m("anthropic/claude-x", "Anthropic: Claude X"),
            m("openai/gpt-4o-mini", "OpenAI: GPT-4o-mini"),
            m("google/gemini-flash", "Google: Gemini Flash"),
        ]
    }

    #[test]
    fn fuzzy_rows_with_the_typed_id_first() {
        let list = models();
        let mut picker = ModelPicker::new(1, Rect::default());
        assert_eq!(picker.rows(&list).len(), 3);
        picker.filter = LineEdit::new("gpt4omini");
        let rows = picker.rows(&list);
        assert_eq!(rows[0], ModelRow::Typed("gpt4omini".to_owned()));
        assert_eq!(
            row_id(&rows[1], &list).as_deref(),
            Some("openai/gpt-4o-mini")
        );
        picker.filter_changed(rows.len());
        assert_eq!(picker.highlighted, 1, "the best model, not the typed text");
        // An exact id is not repeated as typed text.
        picker.filter = LineEdit::new("openai/gpt-4o-mini");
        assert_eq!(picker.rows(&list)[0], ModelRow::Model(1));
        // With no list (offline), typing an id still works.
        picker.filter = LineEdit::new("x/custom");
        assert_eq!(picker.rows(&[]), [ModelRow::Typed("x/custom".to_owned())]);
    }

    #[test]
    fn details_and_status_texts() {
        let m = &models()[1];
        assert_eq!(model_detail(m), "128k ctx \u{b7} $0.15 / $0.60 per M");
        let free = ModelInfo {
            prompt_per_mtok: 0.0,
            completion_per_mtok: 0.0,
            context_length: 512,
            ..m.clone()
        };
        assert_eq!(model_detail(&free), "512 ctx \u{b7} free");
        assert_eq!(
            status_text(Some(&KeyStatus::Set(KeySource::Environment))),
            "Key: Environment (OPENROUTER_API_KEY)"
        );
        assert!(
            status_text(Some(&KeyStatus::NoKeyring { env: false })).contains("OPENROUTER_API_KEY")
        );
    }

    #[test]
    fn a_batch_id_is_not_offered() {
        let mut picker = ModelPicker::new(1, Rect::default());
        picker.filter = LineEdit::new("openai/gpt-4o-mini:batch");
        assert!(picker.rows(&models()).is_empty());
        picker.filter = LineEdit::new("openai/gpt-4o-mini:free");
        assert_eq!(
            picker.rows(&models())[0],
            ModelRow::Typed("openai/gpt-4o-mini:free".to_owned())
        );
    }
}
