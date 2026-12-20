//! The modal's form (SPEC 32): a saved command being edited, or the values of
//! a command's variables.

use std::collections::BTreeMap;
use std::path::PathBuf;

use super::settings::controls::LineEdit;
use crate::api::vars::{Resolver, tokens};
use crate::project::commands::{CommandScope, SavedCommand, new_id};
use crate::project::tasks::{Task, TaskKey};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormKind {
    /// A new command (`id: None`) or an edit of one.
    Command {
        scope: CommandScope,
        id: Option<String>,
    },
    /// The values of a saved command about to run, and the confirmation of
    /// one that comes from the repository.
    Run {
        command: SavedCommand,
        /// Variable names, in the order of the fields.
        names: Vec<String>,
        new_terminal: bool,
        /// Remember the approval of the repository's command.
        approve: bool,
        port: Option<u16>,
        /// The command with the shell's references instead of `{{env.X}}`,
        /// and the names it uses.
        template: String,
        env: Vec<String>,
    },
    /// The parameters of a `just` recipe: for its own terminal (`task`) or
    /// for the focused one.
    Task {
        command: String,
        names: Vec<String>,
        task: Option<TaskKey>,
    },
    /// The value of a key of a `.env` file (v1.10.0).
    Env {
        file: PathBuf,
        key: String,
        quote: bool,
        /// The value shows as typed.
        shown: bool,
    },
}

/// Parts of the `.env` form that are not fields, as field indexes.
pub const QUOTE_SWITCH: usize = 1;
pub const SHOW_VALUE: usize = 2;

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
    /// Exactly what `Enter` will run.
    pub preview: Option<String>,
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
            preview: None,
        };
        form.sync_defaults(&c.defaults);
        form
    }

    /// The form shown before running `command`: one field per variable,
    /// filled with its last value or its default.
    pub fn run(
        command: SavedCommand,
        last: impl Fn(&str) -> Option<String>,
        new_terminal: bool,
        approve: bool,
        port: Option<u16>,
        (template, env): (String, Vec<String>),
    ) -> Self {
        let names = variables(&command.command);
        let fields = names
            .iter()
            .map(|name| {
                let value = last(name).or_else(|| command.defaults.get(name).cloned());
                FormField::new(name.clone(), value.as_deref().unwrap_or(""), "")
            })
            .collect();
        let title = if approve {
            format!(
                "\u{ab}{}\u{bb} comes from the repository: run it?",
                command.name
            )
        } else {
            command.name.clone()
        };
        let mut form = Self {
            kind: FormKind::Run {
                command,
                names,
                new_terminal,
                approve,
                port,
                template,
                env,
            },
            title,
            fields,
            focus: 0,
            error: None,
            preview: None,
        };
        form.update_preview();
        form
    }

    /// The value of `key`, missing or empty in `file`.
    pub fn env(file: PathBuf, key: &str, quote: bool) -> Self {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        Self {
            title: format!("Add {key} to {name}"),
            fields: vec![FormField::new("Value", "", "Paste the value")],
            kind: FormKind::Env {
                file: file.clone(),
                key: key.to_owned(),
                quote,
                shown: false,
            },
            focus: 0,
            error: None,
            preview: None,
        }
    }

    /// Whether the fields draw as dots.
    pub fn hidden(&self) -> bool {
        matches!(self.kind, FormKind::Env { shown: false, .. })
    }

    /// Turns the quotes switch or the eye, whose index is `part`. `false`
    /// for a field.
    pub fn press_part(&mut self, part: usize) -> bool {
        let FormKind::Env { quote, shown, .. } = &mut self.kind else {
            return false;
        };
        match part {
            QUOTE_SWITCH => *quote = !*quote,
            SHOW_VALUE => *shown = !*shown,
            _ => return false,
        }
        self.error = None;
        true
    }

    /// The required parameters of a recipe, for the task's own terminal.
    pub fn task(task: &Task) -> Self {
        Self::params(&task.command, &task.params, Some(task.key.clone()))
    }

    /// The same, to type at the focused terminal.
    pub fn task_here(command: &str, params: &[String]) -> Self {
        Self::params(command, params, None)
    }

    fn params(command: &str, params: &[String], task: Option<TaskKey>) -> Self {
        let title = match &task {
            Some(key) => key.name.clone(),
            None => "Run in focused terminal".to_owned(),
        };
        let mut form = Self {
            kind: FormKind::Task {
                command: command.to_owned(),
                names: params.to_vec(),
                task,
            },
            title,
            fields: params
                .iter()
                .map(|p| FormField::new(p.clone(), "", ""))
                .collect(),
            focus: 0,
            error: None,
            preview: None,
        };
        form.update_preview();
        form
    }

    /// The variables and their typed values.
    pub fn values(&self) -> BTreeMap<String, String> {
        match &self.kind {
            FormKind::Run { names, .. } | FormKind::Task { names, .. } => names
                .iter()
                .cloned()
                .zip(self.fields.iter().map(|f| f.edit.text.clone()))
                .collect(),
            FormKind::Command { .. } | FormKind::Env { .. } => BTreeMap::new(),
        }
    }

    fn update_preview(&mut self) {
        let values = self.values();
        match &self.kind {
            FormKind::Run { template, port, .. } => {
                let resolver = Resolver::from_values(values, *port);
                self.preview = Some(resolver.resolve(template));
            }
            FormKind::Task { command, .. } => {
                let resolver = Resolver::from_values(values, None);
                self.preview = Some(resolver.resolve(command));
            }
            FormKind::Command { .. } | FormKind::Env { .. } => {}
        }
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
        if matches!(self.kind, FormKind::Run { .. } | FormKind::Task { .. }) {
            self.update_preview();
        } else if self.focus == COMMAND {
            self.sync_defaults(&BTreeMap::new());
        }
    }

    pub fn move_focus(&mut self, back: bool) {
        // The switch of the `.env` form takes the focus too.
        let switch = usize::from(matches!(self.kind, FormKind::Env { .. }));
        let n = (self.fields.len() + switch).max(1);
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
            _ => new_id(),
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
    fn running_shows_the_final_command() {
        let command = SavedCommand {
            id: "c_1".into(),
            name: "Serve".into(),
            command: r"serve {{dir}} -p {{port}} \{{raw}} {{missing}}".into(),
            defaults: BTreeMap::from([("port".into(), "80".into()), ("dir".into(), ".".into())]),
            ..SavedCommand::default()
        };
        let last = |name: &str| (name == "dir").then(|| "my site".to_owned());
        let template = (command.command.clone(), Vec::new());
        let mut form = Form::run(command, last, false, false, None, template);
        assert_eq!(
            form.preview.as_deref(),
            Some("serve my site -p 80 {{raw}} ")
        );
        form.focus = 1;
        form.fields[1].edit.insert_str("80");
        form.edited();
        assert_eq!(
            form.preview.as_deref(),
            Some("serve my site -p 8080 {{raw}} ")
        );
    }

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
