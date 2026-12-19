//! The modal's form (SPEC 32): a saved command being edited, or the values of
//! a command's variables.

use std::collections::BTreeMap;

use super::settings::controls::LineEdit;
use crate::api::vars::tokens;
use crate::project::commands::{CommandScope, SavedCommand, new_id};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormKind {
    /// A new command (`id: None`) or an edit of one.
    Command {
        scope: CommandScope,
        id: Option<String>,
    },
}

#[derive(Debug, Clone)]
pub struct FormField {
    pub label: String,
    pub edit: LineEdit,
    pub hint: &'static str,
}

impl FormField {
    fn new(label: impl Into<String>, text: &str, hint: &'static str) -> Self {
        let mut edit = LineEdit::new(text);
        edit.all_selected = false;
        edit.cursor = edit.text.len();
        Self {
            label: label.into(),
            edit,
            hint,
        }
    }
}

/// Fields of a command before the defaults of its variables.
const COMMAND_FIELDS: usize = 3;
const COMMAND: usize = 2;

#[derive(Debug, Clone)]
pub struct Form {
    pub kind: FormKind,
    pub title: String,
    pub fields: Vec<FormField>,
    pub focus: usize,
    pub error: Option<String>,
}

/// The `{{variables}}` of `command` a form asks for, each once, in order.
pub fn variables(command: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in tokens(command).into_iter().filter_map(|t| t.name) {
        if !name.starts_with('$') && !name.starts_with("env.") && !out.iter().any(|n| n == name) {
            out.push(name.to_owned());
        }
    }
    out
}

impl Form {
    pub fn command(scope: CommandScope, of: Option<&SavedCommand>) -> Self {
        let empty = SavedCommand::default();
        let c = of.unwrap_or(&empty);
        let verb = if of.is_some() { "Edit" } else { "New" };
        let mut form = Self {
            kind: FormKind::Command {
                scope,
                id: of.map(|c| c.id.clone()),
            },
            title: format!("{verb} command \u{b7} {}", scope.title()),
            fields: vec![
                FormField::new("Name", &c.name, "Start the dev server"),
                FormField::new("Description", &c.description, "Optional"),
                FormField::new("Command", &c.command, "pnpm dev --port {{port}}"),
            ],
            focus: 0,
            error: None,
        };
        form.sync_defaults(&c.defaults);
        form
    }

    /// One `Default for` field per variable of the command, keeping what was
    /// typed.
    fn sync_defaults(&mut self, saved: &BTreeMap<String, String>) {
        if !matches!(self.kind, FormKind::Command { .. }) {
            return;
        }
        let typed: BTreeMap<String, String> = self.defaults();
        let names = variables(&self.fields[COMMAND].edit.text);
        self.fields.truncate(COMMAND_FIELDS);
        for name in names {
            let value = typed.get(&name).or_else(|| saved.get(&name));
            self.fields.push(FormField::new(
                format!("Default for {name}"),
                value.map_or("", String::as_str),
                "Optional",
            ));
        }
    }

    fn defaults(&self) -> BTreeMap<String, String> {
        self.fields
            .iter()
            .skip(COMMAND_FIELDS)
            .filter(|f| !f.edit.text.is_empty())
            .filter_map(|f| {
                let name = f.label.strip_prefix("Default for ")?;
                Some((name.to_owned(), f.edit.text.clone()))
            })
            .collect()
    }

    /// Call after the focused field changed.
    pub fn edited(&mut self) {
        self.error = None;
        if self.focus == COMMAND {
            self.sync_defaults(&BTreeMap::new());
        }
    }

    pub fn move_focus(&mut self, back: bool) {
        let n = self.fields.len().max(1);
        self.focus = (self.focus + if back { n - 1 } else { 1 }) % n;
    }

    /// The command as typed, or why it cannot be saved.
    pub fn saved_command(&self) -> Result<SavedCommand, &'static str> {
        let text = |i: usize| self.fields.get(i).map_or("", |f| f.edit.text.trim());
        let (name, command) = (text(0), text(COMMAND));
        if name.is_empty() {
            return Err("Give the command a name");
        }
        if command.is_empty() {
            return Err("Type the command to run");
        }
        let id = match &self.kind {
            FormKind::Command { id: Some(id), .. } => id.clone(),
            FormKind::Command { id: None, .. } => new_id(),
        };
        Ok(SavedCommand {
            id,
            name: name.to_owned(),
            description: text(1).to_owned(),
            command: command.to_owned(),
            defaults: self.defaults(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_form_asks_for_the_defaults_of_its_variables() {
        let mut form = Form::command(CommandScope::Local, None);
        assert!(form.saved_command().is_err());
        form.fields[0].edit.insert_str("Dev");
        form.fields[2]
            .edit
            .insert_str(r"run {{a}} {{$uuid}} {{env.X}} {{a}} \{{no}}");
        form.focus = 2;
        form.edited();
        assert_eq!(form.fields.len(), 4);
        assert_eq!(form.fields[3].label, "Default for a");
        form.fields[3].edit.insert_str("1");
        form.fields[2].edit.insert_str(" {{b}}");
        form.edited();
        let saved = form.saved_command().unwrap();
        assert_eq!(saved.defaults.get("a").map(String::as_str), Some("1"));
        assert!(saved.id.starts_with("c_") && saved.id.len() == 18);
    }
}
