//! The project's tasks (SPEC 32): `package.json` scripts, Cargo's commands,
//! `make` targets and `just` recipes. Every file is read as text; no tool
//! runs.

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::suggest::worker::{parse_cargo_aliases, parse_make_targets};

/// Files larger than this are skipped.
const MAX_FILE: u64 = 1024 * 1024;
/// Per source and folder.
const MAX_TASKS: usize = 300;
const MAX_MEMBERS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskSource {
    Npm,
    Cargo,
    Make,
    Just,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TaskKey {
    pub source: TaskSource,
    /// The folder of its file.
    pub folder: PathBuf,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub key: TaskKey,
    /// Run in `key.folder`; `just` parameters appear as `{{name}}`.
    pub command: String,
    /// Required `just` parameters.
    pub params: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskGroup {
    pub folder: PathBuf,
    /// The folder relative to the root, `.` for the root itself.
    pub label: String,
    pub tasks: Vec<Task>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tasks {
    pub groups: Vec<TaskGroup>,
    /// A cap left something out.
    pub truncated: bool,
}

/// The tasks of `cwd` and its parents up to `root`, plus Cargo's workspace
/// members. No other folder below is looked at.
pub fn load(cwd: &Path, root: &Path) -> Tasks {
    let mut folders: Vec<PathBuf> = if cwd.starts_with(root) {
        cwd.ancestors()
            .take_while(|a| a.starts_with(root))
            .map(Path::to_path_buf)
            .collect()
    } else {
        vec![cwd.to_path_buf()]
    };
    let mut out = Tasks::default();
    let mut members = Vec::new();
    for folder in &folders {
        if let Some(manifest) = read_toml(folder, "Cargo.toml", &mut out.truncated) {
            members.extend(workspace_members(folder, &manifest, &mut out.truncated));
        }
    }
    for member in members {
        if !folders.contains(&member) {
            folders.push(member);
        }
    }
    for folder in folders {
        let mut tasks = Vec::new();
        for source in [npm, cargo, make, just] {
            let mut found = source(&folder, root, &mut out.truncated);
            if found.len() > MAX_TASKS {
                found.truncate(MAX_TASKS);
                out.truncated = true;
            }
            tasks.append(&mut found);
        }
        if !tasks.is_empty() {
            out.groups.push(TaskGroup {
                label: label(&folder, root),
                folder,
                tasks,
            });
        }
    }
    out
}

fn label(folder: &Path, root: &Path) -> String {
    let relative = folder.strip_prefix(root).unwrap_or(folder);
    let parts: Vec<_> = relative
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect();
    if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    }
}

fn read(folder: &Path, name: &str, truncated: &mut bool) -> Option<String> {
    let file = std::fs::File::open(folder.join(name)).ok()?;
    let mut text = String::new();
    file.take(MAX_FILE + 1).read_to_string(&mut text).ok()?;
    if text.len() as u64 > MAX_FILE {
        *truncated = true;
        return None;
    }
    Some(text)
}

fn read_toml(folder: &Path, name: &str, truncated: &mut bool) -> Option<toml::Value> {
    toml::from_str(&read(folder, name, truncated)?).ok()
}

fn workspace_members(folder: &Path, manifest: &toml::Value, truncated: &mut bool) -> Vec<PathBuf> {
    let patterns = manifest
        .get("workspace")
        .and_then(|w| w.get("members"))
        .and_then(toml::Value::as_array);
    let mut out = Vec::new();
    for pattern in patterns.into_iter().flatten().filter_map(|p| p.as_str()) {
        if let Some(parent) = pattern.strip_suffix("/*") {
            let mut found: Vec<PathBuf> = std::fs::read_dir(folder.join(parent))
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.join("Cargo.toml").is_file())
                .collect();
            found.sort();
            out.append(&mut found);
        } else if !pattern.contains(['*', '?']) && !pattern.contains("..") {
            out.push(folder.join(pattern));
        }
        if out.len() > MAX_MEMBERS {
            out.truncate(MAX_MEMBERS);
            *truncated = true;
            break;
        }
    }
    out
}

fn task(source: TaskSource, folder: &Path, name: &str, command: String) -> Task {
    Task {
        key: TaskKey {
            source,
            folder: folder.to_path_buf(),
            name: name.to_owned(),
        },
        command,
        params: Vec::new(),
    }
}

/// A name as one shell word.
fn word(name: &str) -> String {
    let plain = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || "-_:./@+".contains(c));
    if plain {
        name.to_owned()
    } else {
        format!("\"{}\"", name.replace('"', "\\\""))
    }
}

fn npm(folder: &Path, root: &Path, truncated: &mut bool) -> Vec<Task> {
    let Some(json) = read(folder, "package.json", truncated)
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
    else {
        return Vec::new();
    };
    let Some(scripts) = json.get("scripts").and_then(|s| s.as_object()) else {
        return Vec::new();
    };
    let manager = package_manager(folder, root, truncated);
    scripts
        .keys()
        .map(|name| {
            let command = format!("{manager} run {}", word(name));
            task(TaskSource::Npm, folder, name, command)
        })
        .collect()
}

/// `packageManager`, else the lock file, in the folder or above it up to the
/// root; `npm` without either.
fn package_manager(folder: &Path, root: &Path, truncated: &mut bool) -> &'static str {
    const KNOWN: [&str; 4] = ["pnpm", "yarn", "bun", "npm"];
    for at in folder.ancestors() {
        let declared = read(at, "package.json", truncated)
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|j| {
                let field = j.get("packageManager")?.as_str()?;
                let name = field.split('@').next()?;
                KNOWN.into_iter().find(|k| *k == name)
            });
        if let Some(manager) = declared {
            return manager;
        }
        for (lock, manager) in [
            ("pnpm-lock.yaml", "pnpm"),
            ("yarn.lock", "yarn"),
            ("bun.lockb", "bun"),
            ("bun.lock", "bun"),
            ("package-lock.json", "npm"),
        ] {
            if at.join(lock).is_file() {
                return manager;
            }
        }
        if at == root {
            break;
        }
    }
    "npm"
}

/// The names of `[[bin]]` or `[[example]]` and the `.rs` files of `dir`.
fn targets(folder: &Path, manifest: &toml::Value, table: &str, dir: &str) -> Vec<String> {
    let mut out: Vec<String> = manifest
        .get(table)
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| t.get("name")?.as_str())
        .map(str::to_owned)
        .collect();
    let mut files: Vec<String> = std::fs::read_dir(folder.join(dir))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "rs"))
        .filter_map(|p| Some(p.file_stem()?.to_str()?.to_owned()))
        .collect();
    files.sort();
    for name in files {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

fn cargo(folder: &Path, _root: &Path, truncated: &mut bool) -> Vec<Task> {
    let mut out = Vec::new();
    let mut add = |name: String, args: String| {
        out.push(task(
            TaskSource::Cargo,
            folder,
            &name,
            format!("cargo {args}"),
        ));
    };
    if let Some(manifest) = read_toml(folder, "Cargo.toml", truncated) {
        for verb in ["build", "check", "test", "clippy"] {
            add(verb.to_owned(), verb.to_owned());
        }
        if let Some(package) = manifest.get("package") {
            let mut bins = targets(folder, &manifest, "bin", "src/bin");
            let package = package.get("name").and_then(toml::Value::as_str);
            if folder.join("src/main.rs").is_file()
                && let Some(name) = package
                && !bins.iter().any(|b| b == name)
            {
                bins.insert(0, name.to_owned());
            }
            match bins.as_slice() {
                [] => {}
                [_] => add("run".to_owned(), "run".to_owned()),
                many => {
                    for bin in many {
                        add(format!("run {bin}"), format!("run --bin {}", word(bin)));
                    }
                }
            }
            for example in targets(folder, &manifest, "example", "examples") {
                add(
                    format!("example {example}"),
                    format!("run --example {}", word(&example)),
                );
            }
        }
    }
    for config in ["config.toml", "config"] {
        if let Some(text) = read(&folder.join(".cargo"), config, truncated) {
            for alias in parse_cargo_aliases(&text) {
                add(alias.clone(), word(&alias));
            }
            break;
        }
    }
    out
}

fn make(folder: &Path, _root: &Path, truncated: &mut bool) -> Vec<Task> {
    let Some(text) = ["GNUmakefile", "makefile", "Makefile"]
        .iter()
        .find_map(|name| read(folder, name, truncated))
    else {
        return Vec::new();
    };
    parse_make_targets(&text)
        .into_iter()
        .map(|name| {
            let command = format!("make {}", word(&name));
            task(TaskSource::Make, folder, &name, command)
        })
        .collect()
}

fn just(folder: &Path, _root: &Path, truncated: &mut bool) -> Vec<Task> {
    let Some(text) = ["justfile", ".justfile", "Justfile"]
        .iter()
        .find_map(|name| read(folder, name, truncated))
    else {
        return Vec::new();
    };
    parse_recipes(&text)
        .into_iter()
        .map(|(name, params)| {
            let mut command = format!("just {}", word(&name));
            for param in &params {
                command.push_str(&format!(" {{{{{param}}}}}"));
            }
            Task {
                params,
                ..task(TaskSource::Just, folder, &name, command)
            }
        })
        .collect()
}

/// The public recipes of a justfile and their required parameters.
fn parse_recipes(text: &str) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    let mut private = false;
    for line in text.lines() {
        if line.starts_with('[') {
            private |= line.contains("private");
            continue;
        }
        if line.starts_with([' ', '\t', '#']) || line.trim().is_empty() {
            continue;
        }
        let hidden = std::mem::take(&mut private);
        let line = line.strip_prefix('@').unwrap_or(line);
        let Some((head, rest)) = split_recipe(line) else {
            continue;
        };
        // `name := value` is a variable.
        if rest.starts_with('=') {
            continue;
        }
        let mut words = head.into_iter();
        let Some(name) = words.next() else {
            continue;
        };
        if ["set", "alias", "import", "mod", "export"].contains(&name.as_str())
            || name.starts_with('_')
            || hidden
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || "-_".contains(c))
            || out.iter().any(|(n, _)| *n == name)
        {
            continue;
        }
        let params = words
            .filter(|p| !p.contains('=') && !p.starts_with('*'))
            .map(|p| p.trim_start_matches(['+', '$']).to_owned())
            .filter(|p| !p.is_empty())
            .collect();
        out.push((name, params));
    }
    out
}

/// The words before the `:` that ends a recipe's header (quoted defaults may
/// hold spaces and colons), and what follows it.
fn split_recipe(line: &str) -> Option<(Vec<String>, &str)> {
    let mut words = vec![String::new()];
    let mut quote = None;
    for (at, c) in line.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), _) if c == q => quote = None,
            (None, ':') => {
                words.retain(|w| !w.is_empty());
                return Some((words, &line[at + 1..]));
            }
            (None, ' ' | '\t') => {
                words.push(String::new());
                continue;
            }
            _ => {}
        }
        if let Some(word) = words.last_mut() {
            word.push(c);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/project")
    }

    fn commands<'a>(tasks: &'a Tasks, label: &str) -> Vec<&'a str> {
        tasks
            .groups
            .iter()
            .find(|g| g.label == label)
            .map(|g| g.tasks.iter().map(|t| t.command.as_str()).collect())
            .unwrap_or_default()
    }

    #[test]
    fn the_four_sources_of_the_root_and_the_workspace_members() {
        let root = fixture();
        let tasks = load(&root, &root);
        assert!(!tasks.truncated);
        assert_eq!(
            commands(&tasks, "."),
            [
                "pnpm run dev",
                "pnpm run build",
                "pnpm run lint:fix",
                "cargo build",
                "cargo check",
                "cargo test",
                "cargo clippy",
                "cargo xtask",
                "make all",
                "make build",
                "just build",
                "just deploy {{target}}",
                "just quiet {{files}}",
            ]
        );
        assert_eq!(
            commands(&tasks, "crates/cli"),
            [
                "cargo build",
                "cargo check",
                "cargo test",
                "cargo clippy",
                "cargo run --bin cli",
                "cargo run --bin tool",
                "cargo run --bin extra",
                "cargo run --example hello",
            ]
        );
        assert!(
            commands(&tasks, "web").is_empty(),
            "subfolders are not scanned"
        );
    }

    #[test]
    fn folders_are_grouped_and_the_lock_file_picks_the_manager() {
        let root = fixture();
        let tasks = load(&root.join("web"), &root);
        assert_eq!(tasks.groups[0].label, "web");
        // `packageManager` of the root comes after the folder's own lock.
        assert_eq!(commands(&tasks, "web"), ["pnpm run start"]);
        assert!(tasks.groups.iter().any(|g| g.label == "."));
    }

    #[test]
    fn quoted_defaults_do_not_split_a_recipe() {
        let recipes = parse_recipes("serve host=\"0.0.0.0:80\" dir:\n x\n");
        assert_eq!(recipes, [("serve".to_owned(), vec!["dir".to_owned()])]);
    }
}
