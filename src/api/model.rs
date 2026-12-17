//! The API client's data (SPEC 28): the project file, the local state that
//! never goes to the repository and the response history. Optional fields
//! and default values are not serialized, so the files stay short and their
//! diffs small.

use std::collections::BTreeMap;
use std::hash::{BuildHasher, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

/// The `format` of the project files this build writes.
pub const PROJECT_FORMAT: u32 = 1;

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_true(v: &bool) -> bool {
    *v
}

fn yes() -> bool {
    true
}

/// One API project: a JSON file in the data dir or in `<repo>/.xlr8/api/`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ApiProject {
    pub format: u32,
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<Variable>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub environments: Vec<Environment>,
    /// Root of `inherit`.
    #[serde(default = "Auth::none", skip_serializing_if = "Auth::is_none")]
    pub auth: Auth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<ProxyConfig>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Environment {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<Variable>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Variable {
    pub name: String,
    /// Always `None` when `secret`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub secret: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Item {
    Folder {
        id: String,
        name: String,
        #[serde(default, skip_serializing_if = "Auth::is_inherit")]
        auth: Auth,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        items: Vec<Item>,
    },
    Endpoint(Box<Endpoint>),
}

impl Item {
    pub fn id(&self) -> &str {
        match self {
            Item::Folder { id, .. } => id,
            Item::Endpoint(e) => &e.id,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Item::Folder { name, .. } => name,
            Item::Endpoint(e) => &e.name,
        }
    }

    pub fn set_name(&mut self, new: &str) {
        match self {
            Item::Folder { name, .. } => *name = new.to_owned(),
            Item::Endpoint(e) => e.name = new.to_owned(),
        }
    }

    pub fn children(&self) -> Option<&Vec<Item>> {
        match self {
            Item::Folder { items, .. } => Some(items),
            Item::Endpoint(_) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    #[default]
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
}

impl Method {
    pub const ALL: [Method; 7] = [
        Method::Get,
        Method::Post,
        Method::Put,
        Method::Patch,
        Method::Delete,
        Method::Head,
        Method::Options,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
            Method::Head => "HEAD",
            Method::Options => "OPTIONS",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|m| m.as_str().eq_ignore_ascii_case(text.trim()))
    }

    /// Whether sending the request again has no further effect.
    pub fn is_idempotent(self) -> bool {
        !matches!(self, Method::Post | Method::Patch)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Endpoint {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub method: Method,
    #[serde(default)]
    pub url: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path_params: Vec<KeyValue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub query: Vec<KeyValue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<KeyValue>,
    #[serde(default, skip_serializing_if = "Body::is_none")]
    pub body: Body,
    #[serde(default, skip_serializing_if = "Auth::is_inherit")]
    pub auth: Auth,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub captures: Vec<Capture>,
    #[serde(default, skip_serializing_if = "RequestOptions::is_default")]
    pub options: RequestOptions,
}

impl Endpoint {
    pub fn new(name: &str) -> Self {
        Self {
            id: new_id("e"),
            name: name.to_owned(),
            method: Method::Get,
            url: String::new(),
            path_params: Vec::new(),
            query: Vec::new(),
            headers: Vec::new(),
            body: Body::None,
            auth: Auth::Inherit,
            captures: Vec::new(),
            options: RequestOptions::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct KeyValue {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub value: String,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

impl Default for KeyValue {
    fn default() -> Self {
        Self::new("", "")
    }
}

impl KeyValue {
    pub fn new(key: &str, value: &str) -> Self {
        Self {
            key: key.to_owned(),
            value: value.to_owned(),
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Body {
    #[default]
    None,
    Json {
        text: String,
    },
    Text {
        text: String,
        content_type: String,
    },
    Urlencoded {
        fields: Vec<KeyValue>,
    },
    FormData {
        fields: Vec<FormField>,
    },
    Binary {
        path: Option<PathBuf>,
    },
}

impl Body {
    pub fn is_none(&self) -> bool {
        matches!(self, Body::None)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct FormField {
    pub key: String,
    pub value: FormValue,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FormValue {
    Text(String),
    File(PathBuf),
}

/// Secret values are never stored here: only where they live in the keyring.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Auth {
    #[default]
    Inherit,
    None,
    Bearer,
    Basic {
        username: String,
    },
    ApiKey {
        name: String,
        location: KeyLocation,
    },
}

impl Auth {
    pub fn none() -> Self {
        Auth::None
    }

    pub fn is_none(&self) -> bool {
        matches!(self, Auth::None)
    }

    pub fn is_inherit(&self) -> bool {
        matches!(self, Auth::Inherit)
    }

    /// The keyring field of the secret this auth needs.
    pub fn secret_field(&self) -> Option<&'static str> {
        match self {
            Auth::Bearer => Some("token"),
            Auth::Basic { .. } => Some("password"),
            Auth::ApiKey { .. } => Some("key"),
            Auth::Inherit | Auth::None => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum KeyLocation {
    #[default]
    Header,
    Query,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Capture {
    pub variable: String,
    /// `$.data.token` or `header:Location`.
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct RequestOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_response_mb: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_redirects: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_redirects: Option<u32>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub insecure_tls: bool,
}

impl RequestOptions {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ProxyConfig {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
}

// ---------------------------------------------------------------------------
// Local state and history

/// What stays on this machine: `<data_dir>/api/local/<project_id>.json`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(default)]
pub struct ProjectLocalState {
    pub active_environment: Option<String>,
    /// Scope (`env:<id>` or `project`) → name → value.
    pub values: BTreeMap<String, BTreeMap<String, String>>,
    pub pinned_port: Option<u16>,
    /// Expanded folder ids.
    pub expanded: Vec<String>,
}

/// The global index: `<data_dir>/api/state.json`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(default)]
pub struct ApiIndex {
    pub format: u32,
    pub last_project: Option<String>,
    pub repo_projects_seen: Vec<PathBuf>,
}

/// One past response of an endpoint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct HistoryEntry {
    pub at_unix_ms: i64,
    pub method: Method,
    /// Resolved; secret values are written as `{{name}}`.
    pub url: String,
    pub status: u16,
    pub elapsed_ms: u32,
    pub size_bytes: u64,
    /// Without the sensitive headers.
    pub headers: Vec<(String, String)>,
    /// UTF-8, the first 1 MB; binary bodies store "".
    pub body: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub body_truncated: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub insecure_tls: bool,
}

// ---------------------------------------------------------------------------
// Ids

/// 64 random bits from the standard library's randomly seeded hasher.
pub fn random_u64() -> u64 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    hasher.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    hasher.finish()
}

/// `<prefix>_<16 hex>`.
pub fn new_id(prefix: &str) -> String {
    format!("{prefix}_{:016x}", random_u64())
}

// ---------------------------------------------------------------------------
// Tree operations

impl ApiProject {
    pub fn new(name: &str) -> Self {
        Self {
            format: PROJECT_FORMAT,
            id: new_id("p"),
            name: name.to_owned(),
            variables: Vec::new(),
            environments: Vec::new(),
            auth: Auth::None,
            proxy: None,
            items: Vec::new(),
        }
    }

    pub fn item(&self, id: &str) -> Option<&Item> {
        fn walk<'a>(items: &'a [Item], id: &str) -> Option<&'a Item> {
            items.iter().find_map(|item| {
                if item.id() == id {
                    return Some(item);
                }
                item.children().and_then(|c| walk(c, id))
            })
        }
        walk(&self.items, id)
    }

    pub fn item_mut(&mut self, id: &str) -> Option<&mut Item> {
        fn walk<'a>(items: &'a mut [Item], id: &str) -> Option<&'a mut Item> {
            for item in items {
                if item.id() == id {
                    return Some(item);
                }
                if let Item::Folder { items, .. } = item
                    && let Some(found) = walk(items, id)
                {
                    return Some(found);
                }
            }
            None
        }
        walk(&mut self.items, id)
    }

    pub fn endpoint(&self, id: &str) -> Option<&Endpoint> {
        match self.item(id) {
            Some(Item::Endpoint(e)) => Some(e),
            _ => None,
        }
    }

    pub fn endpoint_mut(&mut self, id: &str) -> Option<&mut Endpoint> {
        match self.item_mut(id) {
            Some(Item::Endpoint(e)) => Some(e),
            _ => None,
        }
    }

    /// The folders from the root down to `id`'s parent.
    pub fn ancestors(&self, id: &str) -> Vec<&Item> {
        fn walk<'a>(items: &'a [Item], id: &str, path: &mut Vec<&'a Item>) -> bool {
            for item in items {
                if item.id() == id {
                    return true;
                }
                if let Some(children) = item.children() {
                    path.push(item);
                    if walk(children, id, path) {
                        return true;
                    }
                    path.pop();
                }
            }
            false
        }
        let mut path = Vec::new();
        if walk(&self.items, id, &mut path) {
            path
        } else {
            Vec::new()
        }
    }

    /// The auth `id` (an endpoint or folder) really uses, and whom it comes
    /// from: `(auth, owner id, owner label)`; the owner id is where the
    /// secret lives in the keyring.
    pub fn effective_auth(&self, id: &str) -> (Auth, String, String) {
        if let Some(item) = self.item(id) {
            let own = match item {
                Item::Folder { auth, .. } => auth,
                Item::Endpoint(e) => &e.auth,
            };
            if !own.is_inherit() {
                return (own.clone(), item.id().to_owned(), item.name().to_owned());
            }
        }
        for folder in self.ancestors(id).into_iter().rev() {
            if let Item::Folder {
                auth,
                id: owner,
                name,
                ..
            } = folder
                && !auth.is_inherit()
            {
                return (auth.clone(), owner.clone(), format!("Folder {name}"));
            }
        }
        let auth = if self.auth.is_inherit() {
            Auth::None
        } else {
            self.auth.clone()
        };
        (auth, self.id.clone(), format!("Project {}", self.name))
    }

    /// Removes `id` from wherever it is.
    pub fn take(&mut self, id: &str) -> Option<Item> {
        fn walk(items: &mut Vec<Item>, id: &str) -> Option<Item> {
            if let Some(index) = items.iter().position(|i| i.id() == id) {
                return Some(items.remove(index));
            }
            items.iter_mut().find_map(|item| match item {
                Item::Folder { items, .. } => walk(items, id),
                Item::Endpoint(_) => None,
            })
        }
        walk(&mut self.items, id)
    }

    /// The children of `folder` (`None`: the root).
    pub fn children_mut(&mut self, folder: Option<&str>) -> Option<&mut Vec<Item>> {
        match folder {
            None => Some(&mut self.items),
            Some(id) => match self.item_mut(id) {
                Some(Item::Folder { items, .. }) => Some(items),
                _ => None,
            },
        }
    }

    /// Where `id` is: its folder (`None`: the root) and position.
    pub fn position(&self, id: &str) -> Option<(Option<String>, usize)> {
        self.item(id)?;
        let parent = self.ancestors(id).last().map(|f| f.id().to_owned());
        let siblings = match &parent {
            None => &self.items,
            Some(p) => self.item(p)?.children()?,
        };
        let index = siblings.iter().position(|i| i.id() == id)?;
        Some((parent, index))
    }

    /// Inserts `item` in `folder` at `index` (clamped).
    pub fn insert(&mut self, folder: Option<&str>, index: usize, item: Item) -> bool {
        match self.children_mut(folder) {
            Some(children) => {
                let index = index.min(children.len());
                children.insert(index, item);
                true
            }
            None => false,
        }
    }

    /// Moves `id` to `folder` at `index`; a folder never goes into itself.
    pub fn move_item(&mut self, id: &str, folder: Option<&str>, index: usize) -> bool {
        if let Some(target) = folder {
            if target == id || self.ancestors(target).iter().any(|f| f.id() == id) {
                return false;
            }
            if !matches!(self.item(target), Some(Item::Folder { .. })) {
                return false;
            }
        }
        let Some((from, at)) = self.position(id) else {
            return false;
        };
        // Removing an earlier sibling shifts the target slot.
        let index = if from.as_deref() == folder && at < index {
            index - 1
        } else {
            index
        };
        match self.take(id) {
            Some(item) => self.insert(folder, index, item),
            None => false,
        }
    }

    /// A copy of `id` with new ids, right after it; returns the new id.
    pub fn duplicate(&mut self, id: &str) -> Option<String> {
        fn renew(item: &mut Item) {
            match item {
                Item::Folder { id, items, .. } => {
                    *id = new_id("f");
                    items.iter_mut().for_each(renew);
                }
                Item::Endpoint(e) => e.id = new_id("e"),
            }
        }
        let (folder, index) = self.position(id)?;
        let mut copy = self.item(id)?.clone();
        renew(&mut copy);
        let name = format!("{} copy", copy.name());
        copy.set_name(&name);
        let new = copy.id().to_owned();
        self.insert(folder.as_deref(), index + 1, copy)
            .then_some(new)
    }

    /// Every endpoint id in the tree.
    pub fn endpoint_ids(&self) -> Vec<String> {
        fn walk(items: &[Item], out: &mut Vec<String>) {
            for item in items {
                match item {
                    Item::Folder { items, .. } => walk(items, out),
                    Item::Endpoint(e) => out.push(e.id.clone()),
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.items, &mut out);
        out
    }

    pub fn environment(&self, id: &str) -> Option<&Environment> {
        self.environments.iter().find(|e| e.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(id: &str, auth: Auth, items: Vec<Item>) -> Item {
        Item::Folder {
            id: id.to_owned(),
            name: id.to_owned(),
            auth,
            items,
        }
    }

    fn endpoint(id: &str) -> Item {
        let mut e = Endpoint::new(id);
        e.id = id.to_owned();
        Item::Endpoint(Box::new(e))
    }

    fn sample() -> ApiProject {
        let mut p = ApiProject::new("Shop");
        p.auth = Auth::Bearer;
        p.items = vec![
            folder(
                "users",
                Auth::Basic {
                    username: "a".to_owned(),
                },
                vec![
                    folder("admin", Auth::Inherit, vec![endpoint("ban")]),
                    endpoint("list"),
                ],
            ),
            endpoint("health"),
        ];
        p
    }

    #[test]
    fn json_round_trips_and_omits_defaults() {
        let mut p = sample();
        p.endpoint_mut("list").expect("endpoint").query = vec![KeyValue::new("page", "1")];
        let text = serde_json::to_string_pretty(&p).expect("serialize");
        assert_eq!(serde_json::from_str::<ApiProject>(&text).expect("parse"), p);
        assert_eq!(serde_json::to_string_pretty(&p).expect("again"), text);
        for absent in ["\"body\"", "\"options\"", "\"enabled\"", "\"captures\""] {
            assert!(!text.contains(absent), "{absent} in {text}");
        }
    }

    #[test]
    fn auth_is_inherited_up_to_the_project() {
        let p = sample();
        let (auth, owner, label) = p.effective_auth("ban");
        assert!(matches!(auth, Auth::Basic { .. }));
        assert_eq!((owner.as_str(), label.as_str()), ("users", "Folder users"));
        let (auth, owner, _) = p.effective_auth("health");
        assert_eq!((auth, owner), (Auth::Bearer, p.id.clone()));
    }

    #[test]
    fn move_duplicate_and_remove() {
        let mut p = sample();
        assert!(!p.move_item("users", Some("admin"), 0), "into itself");
        assert!(p.move_item("health", Some("admin"), 0));
        assert_eq!(p.position("health"), Some((Some("admin".to_owned()), 0)));
        assert!(p.move_item("health", Some("admin"), 2));
        assert_eq!(p.position("health"), Some((Some("admin".to_owned()), 1)));
        let copy = p.duplicate("users").expect("copy");
        assert_eq!(p.position(&copy), Some((None, 1)));
        assert_eq!(p.endpoint_ids().len(), 6);
        assert!(p.take(&copy).is_some());
        assert_eq!(p.endpoint_ids().len(), 3);
    }

    #[test]
    fn ids_are_distinct() {
        let a = new_id("e");
        assert_eq!(a.len(), 18);
        assert_ne!(a, new_id("e"));
    }
}
