//! The phone's Project view (SPEC 33): saved commands, the project's tasks
//! and what `.env` lacks. Runs on `remote-files`; it reads names only, never
//! a value, and runs nothing.

use std::path::Path;

use super::protocol::{ProjectItem, ServerMsg};
use crate::project::commands::Store;
use crate::project::env::{self, EnvKeyState};
use crate::project::tasks::{self, TaskSource};

pub fn project(seq: u64, cwd: &Path, root: &Path, data_dir: &Path) -> ServerMsg {
    let store = Store {
        data_dir: data_dir.to_path_buf(),
        root: root.to_path_buf(),
    };
    let mut items: Vec<ProjectItem> = store
        .load()
        .commands
        .into_iter()
        .map(|(scope, c)| ProjectItem {
            group: scope.title().to_owned(),
            name: c.name,
            command: c.command,
            defaults: c.defaults,
        })
        .collect();
    for group in tasks::load(cwd, root).groups {
        for task in group.tasks {
            let source = match task.key.source {
                TaskSource::Npm => "package.json",
                TaskSource::Cargo => "Cargo",
                TaskSource::Make => "Makefile",
                TaskSource::Just => "justfile",
            };
            let folder = if group.label == "." {
                String::new()
            } else {
                format!(" · {}", group.label)
            };
            items.push(ProjectItem {
                group: format!("{source}{folder}"),
                name: task.key.name,
                command: task.command,
                defaults: Default::default(),
            });
        }
    }
    let env = env::view(cwd, root, None);
    ServerMsg::Project {
        seq,
        items,
        missing: env
            .entries
            .into_iter()
            .filter(|e| e.state == EnvKeyState::Missing)
            .map(|e| e.key)
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_and_missing_keys_without_values() {
        let root = std::env::temp_dir().join(format!("xlr8-project-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("package.json"), r#"{"scripts":{"dev":"vite"}}"#).unwrap();
        std::fs::write(root.join(".env"), "TOKEN=very-secret\n").unwrap();
        std::fs::write(root.join(".env.example"), "TOKEN=\nPORT=\n").unwrap();
        let message = project(1, &root, &root, &root.join("data"));
        assert!(!message.to_json().contains("very-secret"));
        let ServerMsg::Project { items, missing, .. } = message else {
            panic!("not a project");
        };
        assert_eq!(missing, ["PORT"]);
        assert_eq!(
            (items[0].name.as_str(), items[0].group.as_str()),
            ("dev", "package.json")
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
