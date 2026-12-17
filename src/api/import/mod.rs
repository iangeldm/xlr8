//! Importing collections and specifications (SPEC 28). Each importer makes a
//! new project plus the secrets that go to the keyring. Runs on `api-io`.

pub mod openapi;
pub mod postman;

use super::model::{ApiProject, Item};

/// Endpoints an import stops at.
pub const MAX_ENDPOINTS: usize = 5_000;

#[derive(Debug)]
pub struct Imported {
    pub project: ApiProject,
    /// `(keyring account, value)`.
    pub secrets: Vec<(String, String)>,
    pub warnings: Vec<String>,
}

impl Imported {
    /// «Imported 42 endpoints in 6 folders, 3 warnings».
    pub fn summary(&self) -> String {
        fn folders(items: &[Item]) -> usize {
            items
                .iter()
                .filter_map(Item::children)
                .map(|c| 1 + folders(c))
                .sum()
        }
        let plural = |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
        format!(
            "Imported {} in {}, {}",
            plural(self.project.endpoint_ids().len(), "endpoint"),
            plural(folders(&self.project.items), "folder"),
            plural(self.warnings.len(), "warning"),
        )
    }
}

/// Reads a Postman v2.1 collection or an OpenAPI 3 document (JSON or YAML).
pub fn import(text: &str) -> Result<Imported, String> {
    let value = match serde_json::from_str::<serde_json::Value>(text) {
        Ok(value) => value,
        Err(err) => {
            if text.trim_start().starts_with('{') {
                return Err(format!("Invalid JSON: {err}"));
            }
            openapi::from_yaml(text)?
        }
    };
    if value.get("openapi").is_some() {
        openapi::import(&value)
    } else if value.get("swagger").is_some() {
        Err("Swagger 2.0 is not supported; use OpenAPI 3".to_owned())
    } else if value.get("info").is_some() && value.get("item").is_some() {
        postman::import(&value)
    } else {
        Err("Not a Postman v2.1 collection or an OpenAPI 3 document".to_owned())
    }
}
