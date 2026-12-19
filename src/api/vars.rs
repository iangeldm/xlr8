//! `{{name}}` variables (SPEC 28): active environment → project → dynamic.
//! There is no recursion: a value holding `{{x}}` is sent as it is. `\{{`
//! writes a literal `{{`.

use std::collections::BTreeMap;
use std::ops::Range;
use std::time::{SystemTime, UNIX_EPOCH};

use super::model::{ApiProject, ProjectLocalState, Variable, random_u64};

pub const PORT: &str = "$port";
pub const TIMESTAMP: &str = "$timestamp";
pub const UUID: &str = "$uuid";

/// Where a variable comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// The environment's name.
    Environment(String),
    Project,
    /// A key of the project's `.env` (SPEC 32), always a secret.
    EnvFile,
    Dynamic,
}

impl Scope {
    pub fn label(&self) -> &str {
        match self {
            Scope::Environment(name) => name,
            Scope::Project => "Project",
            Scope::EnvFile => ".env",
            Scope::Dynamic => "Dynamic",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// `None`: a secret not read yet.
    pub value: Option<String>,
    pub secret: bool,
    pub scope: Scope,
    /// Keyring account of a secret.
    pub account: Option<String>,
}

/// The variables a request sees.
#[derive(Debug, Clone, Default)]
pub struct Resolver {
    entries: BTreeMap<String, Entry>,
    /// What `{{$port}}` stands for, once a server was seen.
    pub port: Option<u16>,
}

/// The key of the project scope in [`ProjectLocalState::values`].
pub const PROJECT_SCOPE: &str = "project";

pub fn env_scope(id: &str) -> String {
    format!("env:{id}")
}

/// The keyring account of a secret variable.
pub fn variable_account(project: &str, scope: &str, name: &str) -> String {
    format!("api/{project}/{scope}/{name}")
}

impl Resolver {
    /// The variables of a saved command (SPEC 32): no API project.
    pub fn from_values(values: BTreeMap<String, String>, port: Option<u16>) -> Self {
        let entries = values
            .into_iter()
            .map(|(name, value)| {
                let entry = Entry {
                    value: Some(value),
                    secret: false,
                    scope: Scope::Project,
                    account: None,
                };
                (name, entry)
            })
            .collect();
        Self { entries, port }
    }

    pub fn new(project: &ApiProject, local: &ProjectLocalState, port: Option<u16>) -> Self {
        let mut me = Self {
            entries: BTreeMap::new(),
            port: local.pinned_port.or(port),
        };
        me.add(
            project,
            local,
            PROJECT_SCOPE,
            &project.variables,
            &Scope::Project,
        );
        // The environment goes last: it wins.
        if let Some(env) = local
            .active_environment
            .as_deref()
            .and_then(|id| project.environment(id))
        {
            me.add(
                project,
                local,
                &env_scope(&env.id),
                &env.variables,
                &Scope::Environment(env.name.clone()),
            );
        }
        me
    }

    fn add(
        &mut self,
        project: &ApiProject,
        local: &ProjectLocalState,
        key: &str,
        variables: &[Variable],
        scope: &Scope,
    ) {
        let locals = local.values.get(key);
        let mut put = |name: &str, value: Option<String>, secret: bool| {
            let entry = Entry {
                value,
                secret,
                scope: scope.clone(),
                account: secret.then(|| variable_account(&project.id, key, name)),
            };
            self.entries.insert(name.to_owned(), entry);
        };
        for v in variables {
            if v.name.is_empty() {
                continue;
            }
            let value = if v.secret {
                None
            } else {
                locals
                    .and_then(|m| m.get(&v.name))
                    .cloned()
                    .or_else(|| v.value.clone())
            };
            put(&v.name, value.or((!v.secret).then(String::new)), v.secret);
        }
        // Captured values of variables the file does not declare.
        for (name, value) in locals.into_iter().flatten() {
            if !variables.iter().any(|v| &v.name == name) {
                put(name, Some(value.clone()), false);
            }
        }
    }

    /// `{{env.KEY}}` for a key of the `.env`; `value` is `None` until the
    /// request is sent.
    pub fn add_env(&mut self, key: &str, value: Option<String>) {
        let entry = Entry {
            value,
            secret: true,
            scope: Scope::EnvFile,
            account: None,
        };
        self.entries.insert(format!("env.{key}"), entry);
    }

    pub fn get(&self, name: &str) -> Option<&Entry> {
        self.entries.get(name)
    }

    /// The secrets to read before sending: `(name, account)`.
    pub fn secrets(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries
            .iter()
            .filter_map(|(name, e)| Some((name.as_str(), e.account.as_deref()?)))
    }

    /// The value of a secret, once read.
    pub fn set_secret(&mut self, name: &str, value: String) {
        if let Some(entry) = self.entries.get_mut(name) {
            entry.value = Some(value);
        }
    }

    pub fn is_defined(&self, name: &str) -> bool {
        match name {
            TIMESTAMP | UUID => true,
            PORT => self.port.is_some(),
            _ => self.entries.contains_key(name),
        }
    }

    fn value(&self, name: &str) -> Option<String> {
        match name {
            PORT => self.port.map(|p| p.to_string()),
            TIMESTAMP => Some(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs())
                    .to_string(),
            ),
            UUID => Some(uuid_v4()),
            _ => self.entries.get(name)?.value.clone(),
        }
    }

    /// `text` with every variable replaced; unresolved ones stay literal.
    pub fn resolve(&self, text: &str) -> String {
        self.replace(text, false)
    }

    /// Like [`Self::resolve`], but secrets stay as `{{name}}`.
    pub fn resolve_masked(&self, text: &str) -> String {
        self.replace(text, true)
    }

    fn replace(&self, text: &str, mask: bool) -> String {
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        for token in tokens(text) {
            out.push_str(&text[at..token.range.start]);
            at = token.range.end;
            match token.name {
                None => out.push_str("{{"),
                Some(name) if mask && self.get(name).is_some_and(|e| e.secret) => {
                    out.push_str(&text[token.range.clone()]);
                }
                Some(name) => match self.value(name) {
                    Some(value) => out.push_str(&value),
                    None => out.push_str(&text[token.range.clone()]),
                },
            }
        }
        out.push_str(&text[at..]);
        out
    }

    /// The names in `text` that nothing defines.
    pub fn unresolved<'a>(&self, text: &'a str) -> Vec<(Range<usize>, &'a str)> {
        tokens(text)
            .into_iter()
            .filter_map(|t| Some((t.range, t.name?)))
            .filter(|(_, name)| !self.is_defined(name))
            .collect()
    }

    /// Name, scope and shown value of everything that can follow `{{`.
    pub fn candidates(&self, prefix: &str) -> Vec<(String, String, String)> {
        let prefix = prefix.to_lowercase();
        let mut out: Vec<_> = self
            .entries
            .iter()
            .map(|(name, e)| {
                let shown = if e.secret {
                    "••••".to_owned()
                } else {
                    e.value.clone().unwrap_or_default()
                };
                (name.clone(), e.scope.label().to_owned(), shown)
            })
            .collect();
        for (name, shown) in [
            (PORT, self.port.map_or_else(String::new, |p| p.to_string())),
            (TIMESTAMP, "Unix seconds".to_owned()),
            (UUID, "UUID v4".to_owned()),
        ] {
            out.push((name.to_owned(), Scope::Dynamic.label().to_owned(), shown));
        }
        out.retain(|(name, ..)| name.to_lowercase().contains(&prefix));
        out
    }
}

/// A `{{name}}` (`Some`) or an escaped `\{{` (`None`) in a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token<'a> {
    pub range: Range<usize>,
    pub name: Option<&'a str>,
}

pub fn tokens(text: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(found) = text[at..].find("{{") {
        let open = at + found;
        if text[..open].ends_with('\\') {
            out.push(Token {
                range: open - 1..open + 2,
                name: None,
            });
            at = open + 2;
            continue;
        }
        let Some(close) = text[open + 2..].find("}}") else {
            break;
        };
        let close = open + 2 + close;
        let name = text[open + 2..close].trim();
        if name.is_empty() || name.contains(['{', '}']) {
            // `{{{a}}`: try again one byte further.
            at = open + 1;
            continue;
        }
        out.push(Token {
            range: open..close + 2,
            name: Some(name),
        });
        at = close + 2;
    }
    out
}

/// The partial name after an unclosed `{{` before `cursor`: where it starts.
pub fn open_at(text: &str, cursor: usize) -> Option<usize> {
    let before = text.get(..cursor)?;
    let open = before.rfind("{{")?;
    if before[..open].ends_with('\\') {
        return None;
    }
    let partial = &before[open + 2..];
    (!partial.contains(['{', '}', ' ', '\n'])).then_some(open + 2)
}

pub fn uuid_v4() -> String {
    let (a, b) = (random_u64(), random_u64());
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0x0fff,
        0x8000 | ((b >> 48) & 0x3fff),
        b & 0x0000_ffff_ffff_ffff,
    )
}

#[cfg(test)]
mod env_tests {
    use super::*;

    #[test]
    fn env_keys_are_secrets_shown_hidden_and_never_written_masked() {
        let mut vars = Resolver::default();
        vars.add_env("TOKEN", Some("s3cret".into()));
        assert_eq!(vars.resolve("a {{env.TOKEN}}"), "a s3cret");
        assert_eq!(vars.resolve_masked("a {{env.TOKEN}}"), "a {{env.TOKEN}}");
        assert_eq!(vars.unresolved("{{env.NOPE}}").len(), 1);
        let offered = vars.candidates("env.");
        assert_eq!(offered[0].0, "env.TOKEN");
        assert_eq!(offered[0].2, "••••");
        assert_eq!(vars.secrets().count(), 0, "nothing to ask the keyring");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::model::Environment;

    fn var(name: &str, value: &str) -> Variable {
        Variable {
            name: name.to_owned(),
            value: Some(value.to_owned()),
            secret: false,
        }
    }

    fn setup() -> (ApiProject, ProjectLocalState) {
        let mut p = ApiProject::new("x");
        p.variables = vec![var("baseUrl", "http://project"), var("id", "7")];
        p.environments = vec![Environment {
            id: "env_local".to_owned(),
            name: "local".to_owned(),
            variables: vec![
                var("baseUrl", "http://localhost:3000"),
                Variable {
                    name: "token".to_owned(),
                    value: None,
                    secret: true,
                },
            ],
        }];
        let local = ProjectLocalState {
            active_environment: Some("env_local".to_owned()),
            ..ProjectLocalState::default()
        };
        (p, local)
    }

    #[test]
    fn environment_beats_project_and_locals_beat_the_file() {
        let (p, mut local) = setup();
        let r = Resolver::new(&p, &local, None);
        assert_eq!(
            r.resolve("{{baseUrl}}/users/{{ id }}"),
            "http://localhost:3000/users/7"
        );
        local
            .values
            .entry(env_scope("env_local"))
            .or_default()
            .insert("baseUrl".to_owned(), "http://captured".to_owned());
        assert_eq!(
            Resolver::new(&p, &local, None).resolve("{{baseUrl}}"),
            "http://captured"
        );
        local.active_environment = None;
        assert_eq!(
            Resolver::new(&p, &local, None).resolve("{{baseUrl}}"),
            "http://project"
        );
    }

    #[test]
    fn escapes_no_recursion_and_unresolved() {
        let (mut p, local) = setup();
        p.variables.push(var("nest", "{{id}}"));
        let r = Resolver::new(&p, &local, None);
        assert_eq!(
            r.resolve(r"\{{id}} {{nest}} {{nope}}"),
            "{{id}} {{id}} {{nope}}"
        );
        let names: Vec<&str> = r
            .unresolved("{{id}} {{nope}} {{$port}} {{$uuid}}")
            .into_iter()
            .map(|(_, n)| n)
            .collect();
        assert_eq!(names, ["nope", "$port"]);
        assert_eq!(tokens("{{{a}}").len(), 1);
    }

    #[test]
    fn secrets_are_masked_and_filled_later() {
        let (p, local) = setup();
        let mut r = Resolver::new(&p, &local, Some(5173));
        let (name, account) = r.secrets().next().expect("secret");
        assert_eq!(account, format!("api/{}/env:env_local/token", p.id));
        let name = name.to_owned();
        assert_eq!(r.resolve("{{token}}"), "{{token}}", "not read yet");
        r.set_secret(&name, "s3cret".to_owned());
        assert_eq!(r.resolve("{{token}}:{{$port}}"), "s3cret:5173");
        assert_eq!(r.resolve_masked("{{token}}"), "{{token}}");
        let shown = r.candidates("tok");
        assert_eq!((shown.len(), shown[0].2.as_str()), (1, "••••"));
    }

    #[test]
    fn the_completion_context() {
        assert_eq!(open_at("a/{{ba", 6), Some(4));
        assert_eq!(open_at("a/{{ba}}", 8), None);
        assert_eq!(open_at(r"\{{ba", 5), None);
        assert_eq!(open_at("{{", 2), Some(2));
    }

    #[test]
    fn uuids_have_the_version() {
        let id = uuid_v4();
        assert_eq!((id.len(), &id[14..15]), (36, "4"));
    }
}
