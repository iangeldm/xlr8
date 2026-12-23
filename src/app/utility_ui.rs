//! The text utilities of the palette (SPEC 35): opening one with the
//! selection or the clipboard, computing its result on `project-io`, its keys
//! and its buttons. Nothing of the input or the result is kept or logged.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key, NamedKey};

use super::{App, Prompt};
use crate::bindings::Action;
use crate::clipboard::{ClipboardKind, PasteTarget};
use crate::event::UserEvent;
use crate::input::Mods;
use crate::input::reach::Reach;
use crate::project::ProjectEvent;
use crate::ui::palette::{PaletteMode, PaletteState};
use crate::ui::palette_utility::{SelectionSource, UtilityFocus, UtilityPart, UtilityState};
use crate::utilities::{self, Input, Output, UtilityKind};

/// The local time zone's offset at `unix` seconds.
fn offset_at(unix: i64) -> i32 {
    let at = if unix >= 0 {
        UNIX_EPOCH + Duration::from_secs(unix.unsigned_abs())
    } else {
        UNIX_EPOCH - Duration::from_secs(unix.unsigned_abs())
    };
    crate::localtime::local_offset_secs(at)
}

impl App {
    /// The text selected in the focused window and, when it can be replaced,
    /// where it is.
    fn utility_selection(&self) -> (Option<String>, Option<SelectionSource>) {
        let Some(tab) = self.tabs.active() else {
            return (None, None);
        };
        let is_code = tab.view.editor().is_some() || tab.view.diff().is_some();
        if let Some(view) = tab.view.file().filter(|_| is_code) {
            let text = view
                .buffer
                .as_ref()
                .filter(|_| view.is_editable())
                .and_then(|b| b.selected_text())
                .filter(|t| !t.is_empty());
            let source = text.clone().map(|original| SelectionSource {
                tab: tab.id,
                original,
                input_editor: false,
            });
            return (text, source);
        }
        if let Some(text) = tab.editor.selected_text().filter(|t| !t.is_empty()) {
            let source = SelectionSource {
                tab: tab.id,
                original: text.to_owned(),
                input_editor: true,
            };
            return (Some(text.to_owned()), Some(source));
        }
        (self.selection_text(), None)
    }

    /// Opens `kind` over the selection, else the clipboard.
    pub(super) fn open_utility(&mut self, kind: UtilityKind) {
        let (text, source) = self.utility_selection();
        let mut state = UtilityState::new(kind);
        let from_clipboard = state.has_input() && text.is_none();
        if let Some(text) = &text {
            state.input.paste(text);
        }
        state.source = source;
        let mut palette = PaletteState::new(PaletteMode::Utility, Vec::new());
        palette.utility = Some(Box::new(state));
        self.prompt = Prompt::Palette(Box::new(palette));
        if from_clipboard {
            self.clipboard
                .load(ClipboardKind::Clipboard, PasteTarget::UtilityInput);
        }
        self.utility_recompute();
        self.schedule_redraw();
    }

    /// Computes the result of the input on `project-io`; an older answer is
    /// dropped when it arrives.
    pub(super) fn utility_recompute(&mut self) {
        let Prompt::Palette(palette) = &mut self.prompt else {
            return;
        };
        let Some(utility) = &mut palette.utility else {
            return;
        };
        utility.generation += 1;
        let generation = utility.generation;
        let kind = utility.kind;
        let input = Input {
            text: utility.input.text().to_owned(),
            pattern: utility.pattern.text.clone(),
            ignore_case: utility.flags[0],
            multi_line: utility.flags[1],
            dot_all: utility.flags[2],
        };
        let proxy = self.proxy.clone();
        self.project_io.submit(move || {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            let result = utilities::run(kind, &input, now, &offset_at);
            let event = ProjectEvent::Utility { generation, result };
            let _ = proxy.send_event(UserEvent::Project(Box::new(event)));
        });
    }

    pub(super) fn on_utility(&mut self, generation: u64, result: Result<Output, String>) {
        if let Prompt::Palette(palette) = &mut self.prompt
            && let Some(utility) = &mut palette.utility
            && utility.generation == generation
        {
            utility.output = result;
            self.schedule_redraw();
        }
    }

    /// The clipboard arrived: it is the input when nothing was typed yet.
    pub(super) fn utility_paste(&mut self, text: &str) {
        if let Prompt::Palette(palette) = &mut self.prompt
            && let Some(utility) = &mut palette.utility
        {
            match utility.focus {
                UtilityFocus::Input => utility.input.paste(text),
                UtilityFocus::Pattern => utility.pattern.insert_str(text),
            }
            self.utility_recompute();
        }
    }

    pub(super) fn utility_key(&mut self, event: &KeyEvent, mods: Mods, bound: Option<Action>) {
        if event.state != ElementState::Pressed {
            return;
        }
        let primary = if cfg!(target_os = "macos") {
            mods.super_key()
        } else {
            mods.ctrl()
        };
        if matches!(bound, Some(Action::Paste | Action::PasteOrLiteral)) {
            self.clipboard
                .load(ClipboardKind::Clipboard, PasteTarget::UtilityInput);
            return;
        }
        let Prompt::Palette(palette) = &mut self.prompt else {
            return;
        };
        let Some(utility) = &mut palette.utility else {
            return;
        };
        let mut changed = false;
        match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                self.prompt = Prompt::None;
            }
            Key::Named(NamedKey::Enter) if primary => {
                if let Some(text) = utility.copy_text(0) {
                    self.clipboard.store(ClipboardKind::Clipboard, text);
                }
            }
            Key::Named(NamedKey::Tab) if utility.is_regex() => {
                utility.focus = match utility.focus {
                    UtilityFocus::Input => UtilityFocus::Pattern,
                    UtilityFocus::Pattern => UtilityFocus::Input,
                };
            }
            key => match utility.focus {
                UtilityFocus::Pattern => {
                    use crate::ui::settings::controls::EditOutcome;
                    changed = matches!(
                        utility.pattern.handle_key(key, event.text.as_deref(), mods),
                        EditOutcome::Changed
                    );
                }
                UtilityFocus::Input if utility.has_input() => {
                    changed =
                        Self::utility_edit(utility, key, event.text.as_deref(), mods, primary);
                }
                UtilityFocus::Input => {}
            },
        }
        if changed {
            self.utility_recompute();
        }
        self.schedule_redraw();
    }

    /// An editing key of the multi-line input. Whether the text changed.
    fn utility_edit(
        utility: &mut UtilityState,
        key: &Key,
        text: Option<&str>,
        mods: Mods,
        primary: bool,
    ) -> bool {
        let editor = &mut utility.input;
        let extend = mods.shift();
        match key {
            Key::Named(NamedKey::Enter) => {
                editor.insert_newline();
                true
            }
            Key::Named(NamedKey::Backspace) => editor.erase_back(Reach::of(mods)),
            Key::Named(NamedKey::Delete) => editor.erase_forward(Reach::of(mods)),
            Key::Named(NamedKey::ArrowLeft) => {
                editor.go_left(Reach::of_arrow(mods), extend);
                false
            }
            Key::Named(NamedKey::ArrowRight) => {
                editor.go_right(Reach::of_arrow(mods), extend);
                false
            }
            Key::Named(NamedKey::ArrowUp) => {
                editor.move_up(extend);
                false
            }
            Key::Named(NamedKey::ArrowDown) => {
                editor.move_down(extend);
                false
            }
            Key::Named(NamedKey::Home) => {
                editor.move_home(extend);
                false
            }
            Key::Named(NamedKey::End) => {
                editor.move_end(extend);
                false
            }
            Key::Character(c) if primary && c.eq_ignore_ascii_case("a") => {
                editor.select_all();
                false
            }
            _ if primary => false,
            _ => match text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control)) {
                Some(t) => {
                    editor.insert_str(t);
                    true
                }
                None => false,
            },
        }
    }

    pub(super) fn utility_press(&mut self, part: UtilityPart) {
        let Prompt::Palette(palette) = &mut self.prompt else {
            return;
        };
        let Some(utility) = &mut palette.utility else {
            return;
        };
        match part {
            UtilityPart::Input => utility.focus = UtilityFocus::Input,
            UtilityPart::Pattern => utility.focus = UtilityFocus::Pattern,
            UtilityPart::Flag(i) => {
                if let Some(flag) = utility.flags.get_mut(usize::from(i)) {
                    *flag = !*flag;
                }
                self.utility_recompute();
            }
            UtilityPart::Copy(row) => {
                if let Some(text) = utility.copy_text(usize::from(row)) {
                    self.clipboard.store(ClipboardKind::Clipboard, text);
                }
            }
            UtilityPart::New => self.utility_recompute(),
            UtilityPart::ReplaceSelection => self.utility_replace_selection(),
        }
        self.schedule_redraw();
    }

    /// Puts the first result where the selection was, as one `Ctrl+Z` step,
    /// unless that text is not the selection any more.
    fn utility_replace_selection(&mut self) {
        let Prompt::Palette(palette) = &self.prompt else {
            return;
        };
        let Some(utility) = &palette.utility else {
            return;
        };
        let (Some(source), Some(text)) = (utility.source.clone(), utility.copy_text(0)) else {
            return;
        };
        if self.tabs.active_id() != Some(source.tab) {
            return;
        }
        self.prompt = Prompt::None;
        if source.input_editor {
            let Some(tab) = self.tabs.get_mut(source.tab) else {
                return;
            };
            if tab.editor.selected_text() == Some(source.original.as_str()) {
                tab.editor.paste(&text);
            }
            return;
        }
        let edited = self
            .tabs
            .get_mut(source.tab)
            .and_then(|t| t.view.file_mut())
            .and_then(|view| view.buffer.as_mut())
            .and_then(|buffer| {
                let (start, end) = buffer.selection()?;
                (buffer.selected_text().as_deref() == Some(source.original.as_str()))
                    .then(|| buffer.replace_range_atomic(start, end, &text))
            });
        if let Some(line) = edited {
            self.note_active_buffer_edited(line);
        }
    }
}
