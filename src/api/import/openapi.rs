//! OpenAPI 3.0 and 3.1 (SPEC 28): a folder per tag, an endpoint per
//! operation, `servers[0].url` as `{{baseUrl}}`, example bodies and the
//! security schemes as auth. Only internal `$ref`s are followed.

use std::cell::Cell;

use serde_json::{Map, Value, json};
use yaml_rust2::Yaml;

use super::{Imported, MAX_ENDPOINTS};
use crate::api::model::{
    ApiProject, Auth, Body, Endpoint, FormField, FormValue, Item, KeyLocation, KeyValue, Method,
    Variable, new_id,
};
use crate::api::url::{path_rows, url_with_query};

/// Depth of an example made from a schema.
const MAX_DEPTH: usize = 5;
/// Values of an example: wide schemas that name each other multiply.
const MAX_VALUES: usize = 5_000;

pub fn from_yaml(text: &str) -> Result<Value, String> {
    let docs = crate::yaml::load(text)
        .ok_or_else(|| "Invalid YAML: nested too deeply".to_owned())?
        .map_err(|err| format!("Invalid YAML: {err}"))?;
    docs.first()
        .map(|d| to_json(d, 0))
        .ok_or_else(|| "The file is empty".to_owned())
}

fn to_json(yaml: &Yaml, depth: usize) -> Value {
    if depth > 100 {
        return Value::Null;
    }
    match yaml {
        Yaml::String(s) => Value::String(s.clone()),
        Yaml::Integer(n) => json!(n),
        Yaml::Real(s) => s.parse::<f64>().map_or(Value::Null, |n| json!(n)),
        Yaml::Boolean(b) => Value::Bool(*b),
        Yaml::Array(list) => Value::Array(list.iter().map(|v| to_json(v, depth + 1)).collect()),
        Yaml::Hash(map) => Value::Object(
            map.iter()
                .map(|(k, v)| {
                    let key = match k {
                        Yaml::String(s) => s.clone(),
                        Yaml::Integer(n) => n.to_string(),
                        Yaml::Boolean(b) => b.to_string(),
                        other => format!("{other:?}"),
                    };
                    (key, to_json(v, depth + 1))
                })
                .collect(),
        ),
        Yaml::Null | Yaml::Alias(_) | Yaml::BadValue => Value::Null,
    }
}

struct Doc<'a> {
    root: &'a Value,
    /// Values the example being made may still have.
    left: Cell<usize>,
}

impl<'a> Doc<'a> {
    fn new(root: &'a Value) -> Self {
        Self {
            root,
            left: Cell::new(MAX_VALUES),
        }
    }

    /// `node`, or what its internal `$ref` points at.
    fn deref(&self, mut node: &'a Value) -> &'a Value {
        for _ in 0..16 {
            let Some(target) = node
                .get("$ref")
                .and_then(Value::as_str)
                .and_then(|r| r.strip_prefix('#'))
                .and_then(|pointer| self.root.pointer(pointer))
            else {
                break;
            };
            node = target;
        }
        node
    }

    /// An example value of a schema.
    fn example(&self, schema: &'a Value) -> Value {
        self.left.set(MAX_VALUES);
        self.example_at(schema, 0)
    }

    fn example_at(&self, schema: &'a Value, depth: usize) -> Value {
        // `allOf` may name the schema it is in.
        let left = self.left.get();
        if left == 0 || depth > 4 * MAX_DEPTH {
            return Value::Null;
        }
        self.left.set(left - 1);
        let schema = self.deref(schema);
        for key in ["example", "default", "const"] {
            if let Some(v) = schema.get(key) {
                return v.clone();
            }
        }
        if let Some(v) = schema.get("examples").and_then(|e| e.get(0)) {
            return v.clone();
        }
        if let Some(v) = schema.get("enum").and_then(|e| e.get(0)) {
            return v.clone();
        }
        if let Some(all) = schema.get("allOf").and_then(Value::as_array) {
            let mut merged = Map::new();
            for part in all {
                if let Value::Object(map) = self.example_at(part, depth + 1) {
                    merged.extend(map);
                }
            }
            return Value::Object(merged);
        }
        for key in ["oneOf", "anyOf"] {
            if let Some(first) = schema.get(key).and_then(|v| v.get(0))
                && depth < MAX_DEPTH
            {
                return self.example_at(first, depth + 1);
            }
        }
        // 3.1 allows a list of types.
        let kind = match schema.get("type") {
            Some(Value::String(s)) => s.as_str(),
            Some(Value::Array(list)) => list
                .iter()
                .filter_map(Value::as_str)
                .find(|t| *t != "null")
                .unwrap_or("null"),
            _ if schema.get("properties").is_some() => "object",
            _ => "null",
        };
        match kind {
            "object" => {
                let mut map = Map::new();
                if depth < MAX_DEPTH
                    && let Some(props) = schema.get("properties").and_then(Value::as_object)
                {
                    for (name, prop) in props {
                        map.insert(name.clone(), self.example_at(prop, depth + 1));
                    }
                }
                Value::Object(map)
            }
            "array" => match schema.get("items") {
                Some(items) if depth < MAX_DEPTH => json!([self.example_at(items, depth + 1)]),
                _ => json!([]),
            },
            "string" => Value::String(
                match schema.get("format").and_then(Value::as_str) {
                    Some("date") => "2025-01-01",
                    Some("date-time") => "2025-01-01T00:00:00Z",
                    Some("uuid") => "00000000-0000-4000-8000-000000000000",
                    Some("email") => "user@example.com",
                    _ => "string",
                }
                .to_owned(),
            ),
            "integer" | "number" => json!(0),
            "boolean" => json!(false),
            _ => Value::Null,
        }
    }

    /// The example of a media type object.
    fn media_example(&self, media: &'a Value) -> Value {
        if let Some(v) = media.get("example") {
            return v.clone();
        }
        if let Some(v) = media
            .get("examples")
            .and_then(Value::as_object)
            .and_then(|m| m.values().next())
            .and_then(|e| self.deref(e).get("value"))
        {
            return v.clone();
        }
        media.get("schema").map_or(Value::Null, |s| self.example(s))
    }
}

fn str_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn plain(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// The auth of a `security` list: its first requirement.
fn auth_of(doc: &Doc, security: &Value, warnings: &mut Vec<String>) -> Auth {
    let Some(name) = security
        .get(0)
        .and_then(Value::as_object)
        .and_then(|m| m.keys().next())
    else {
        return Auth::None;
    };
    let Some(scheme) = doc
        .root
        .pointer("/components/securitySchemes")
        .and_then(|s| s.get(name))
    else {
        return Auth::None;
    };
    let scheme = doc.deref(scheme);
    match (
        str_of(scheme, "type"),
        str_of(scheme, "scheme").to_ascii_lowercase().as_str(),
    ) {
        ("http", "bearer") | ("oauth2" | "openIdConnect", _) => Auth::Bearer,
        ("http", "basic") => Auth::Basic {
            username: String::new(),
        },
        ("apiKey", _) if str_of(scheme, "in") != "cookie" => Auth::ApiKey {
            name: str_of(scheme, "name").to_owned(),
            location: if str_of(scheme, "in") == "query" {
                KeyLocation::Query
            } else {
                KeyLocation::Header
            },
        },
        _ => {
            let warning = format!("Security scheme {name} is not supported");
            if !warnings.contains(&warning) {
                warnings.push(warning);
            }
            Auth::None
        }
    }
}

/// `{id}` segments as `:id`.
fn convert_path(path: &str) -> String {
    path.split('/')
        .map(
            |s| match s.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                Some(name) => format!(":{name}"),
                None => s.to_owned(),
            },
        )
        .collect::<Vec<_>>()
        .join("/")
}

pub fn import(value: &Value) -> Result<Imported, String> {
    let version = str_of(value, "openapi");
    if !version.starts_with('3') {
        return Err(format!("OpenAPI {version} is not supported"));
    }
    let doc = Doc::new(value);
    let title = value
        .pointer("/info/title")
        .and_then(Value::as_str)
        .unwrap_or("Imported API");
    let mut project = ApiProject::new(title);
    let mut warnings = Vec::new();

    let mut base = value
        .pointer("/servers/0/url")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    if let Some(vars) = value
        .pointer("/servers/0/variables")
        .and_then(Value::as_object)
    {
        for (name, var) in vars {
            base = base.replace(
                &format!("{{{name}}}"),
                &var.get("default").map(plain).unwrap_or_default(),
            );
        }
    }
    project.variables.push(Variable {
        name: "baseUrl".to_owned(),
        value: Some(base.trim_end_matches('/').to_owned()),
        secret: false,
    });
    let global = value.get("security");
    if let Some(security) = global {
        project.auth = auth_of(&doc, security, &mut warnings);
    }

    let mut folders: Vec<(String, Vec<Item>)> = Vec::new();
    let mut root = Vec::new();
    let mut count = 0;
    let paths = value.get("paths").and_then(Value::as_object);
    'paths: for (path, node) in paths.into_iter().flatten() {
        let node = doc.deref(node);
        for (key, operation) in node.as_object().into_iter().flatten() {
            let Some(method) = Method::parse(key) else {
                continue;
            };
            if count >= MAX_ENDPOINTS {
                warnings.push(format!("Stopped at {MAX_ENDPOINTS} endpoints"));
                break 'paths;
            }
            count += 1;
            let name = [
                str_of(operation, "summary"),
                str_of(operation, "operationId"),
            ]
            .into_iter()
            .find(|s| !s.is_empty())
            .map_or_else(|| path.clone(), str::to_owned);
            let mut e = Endpoint::new(&name);
            e.method = method;
            e.url = format!("{{{{baseUrl}}}}{}", convert_path(path));
            parameters(&doc, node, operation, &mut e);
            if let Some(body) = operation.get("requestBody") {
                e.body = body_of(&doc, doc.deref(body), &mut warnings, &name);
            }
            if let Some(security) = operation.get("security") {
                let auth = auth_of(&doc, security, &mut warnings);
                // The same as the project's is inherited.
                if global.is_none() || auth != project.auth {
                    e.auth = auth;
                }
            }
            let item = Item::Endpoint(Box::new(e));
            match operation
                .pointer("/tags/0")
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
            {
                Some(tag) => match folders.iter_mut().find(|(t, _)| t == tag) {
                    Some((_, items)) => items.push(item),
                    None => folders.push((tag.to_owned(), vec![item])),
                },
                None => root.push(item),
            }
        }
    }
    project.items = folders
        .into_iter()
        .map(|(name, items)| Item::Folder {
            id: new_id("f"),
            name,
            auth: Auth::Inherit,
            items,
        })
        .chain(root)
        .collect();
    Ok(Imported {
        project,
        secrets: Vec::new(),
        warnings,
    })
}

fn parameters<'a>(doc: &Doc<'a>, path: &'a Value, operation: &'a Value, e: &mut Endpoint) {
    let list = |node: &'a Value| {
        node.get("parameters")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    // An operation's parameter replaces the path's one of the same name.
    let mut all: Vec<&Value> = list(path).map(|p| doc.deref(p)).collect();
    for p in list(operation).map(|p| doc.deref(p)) {
        all.retain(|o| {
            str_of(o, "name") != str_of(p, "name") || str_of(o, "in") != str_of(p, "in")
        });
        all.push(p);
    }
    let mut known = Vec::new();
    for p in all {
        let name = str_of(p, "name");
        let example = p
            .get("example")
            .cloned()
            .or_else(|| p.get("schema").map(|s| doc.example(s)))
            .map(|v| plain(&v))
            .filter(|v| v != "string")
            .unwrap_or_default();
        let required = p.get("required").and_then(Value::as_bool) == Some(true);
        let row = KeyValue {
            key: name.to_owned(),
            value: example,
            enabled: required,
        };
        match str_of(p, "in") {
            "path" => known.push(KeyValue::new(name, &row.value)),
            "query" => e.query.push(row),
            "header" => e.headers.push(row),
            _ => {}
        }
    }
    e.path_params = path_rows(&e.url, &known);
    e.url = url_with_query(&e.url, &e.query);
}

fn body_of<'a>(doc: &Doc<'a>, body: &'a Value, warnings: &mut Vec<String>, name: &str) -> Body {
    let Some(content) = body.get("content").and_then(Value::as_object) else {
        return Body::None;
    };
    let pick = content
        .iter()
        .find(|(k, _)| k.contains("json"))
        .or_else(|| content.iter().next());
    let Some((mime, media)) = pick else {
        return Body::None;
    };
    let example = doc.media_example(media);
    let fields = || {
        example
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), plain(v)))
    };
    if mime.contains("json") {
        Body::Json {
            text: serde_json::to_string_pretty(&example).unwrap_or_default(),
        }
    } else if mime == "application/x-www-form-urlencoded" {
        Body::Urlencoded {
            fields: fields().map(|(k, v)| KeyValue::new(&k, &v)).collect(),
        }
    } else if mime.starts_with("multipart/") {
        Body::FormData {
            fields: fields()
                .map(|(key, v)| FormField {
                    key,
                    value: FormValue::Text(v),
                    enabled: true,
                })
                .collect(),
        }
    } else if mime == "application/octet-stream" {
        Body::Binary { path: None }
    } else if mime.starts_with("text/") || mime.contains("xml") {
        Body::Text {
            text: plain(&example),
            content_type: mime.clone(),
        }
    } else {
        warnings.push(format!("{name}: {mime} bodies are not supported"));
        Body::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder<'a>(p: &'a ApiProject, name: &str) -> &'a [Item] {
        p.items
            .iter()
            .find(|i| i.name() == name)
            .and_then(Item::children)
            .expect("folder")
    }

    fn endpoint<'a>(items: &'a [Item], name: &str) -> &'a Endpoint {
        items
            .iter()
            .find_map(|i| match i {
                Item::Endpoint(e) if e.name == name => Some(e.as_ref()),
                _ => None,
            })
            .expect("endpoint")
    }

    #[test]
    fn petstore_yaml_30() {
        let text = include_str!("../../../tests/fixtures/api/petstore-3.0.yaml");
        let got = crate::api::import::import(text).expect("imported");
        let p = &got.project;
        assert_eq!(
            p.variables[0].value.as_deref(),
            Some("https://petstore.example.com/v2")
        );
        assert_eq!(p.auth, Auth::Bearer);
        assert_eq!(p.endpoint_ids().len(), 5);
        let pets = folder(p, "pets");
        assert_eq!(pets.len(), 3);
        let list = endpoint(pets, "List pets");
        assert_eq!(list.url, "{{baseUrl}}/pets?limit=20");
        assert!(!list.headers[0].enabled && list.auth.is_inherit());
        let add = endpoint(pets, "Add a pet");
        let Body::Json { text } = &add.body else {
            panic!("json");
        };
        assert!(text.contains("\"name\": \"Rex\""), "{text}");
        let get = endpoint(pets, "getPet");
        assert_eq!(get.url, "{{baseUrl}}/pets/:petId");
        assert_eq!(get.path_params[0].key, "petId");
        assert!(matches!(
            endpoint(folder(p, "admin"), "/pets/{petId}").auth,
            Auth::ApiKey { .. }
        ));
        assert_eq!(endpoint(&p.items, "/health").auth, Auth::None);
    }

    #[test]
    fn petstore_json_31() {
        let text = include_str!("../../../tests/fixtures/api/petstore-3.1.json");
        let got = crate::api::import::import(text).expect("imported");
        let p = &got.project;
        assert_eq!(
            p.variables[0].value.as_deref(),
            Some("http://localhost:4010")
        );
        assert_eq!(p.items.len(), 2);
        let add = endpoint(folder(p, "pets"), "Add a pet");
        assert!(matches!(add.auth, Auth::Basic { .. }));
        assert!(matches!(&add.body, Body::Json { text } if text.contains("Rex")));
        let inventory = endpoint(folder(p, "store"), "Inventory");
        assert_eq!(inventory.query[0].value, "available");
        assert_eq!(
            got.summary(),
            "Imported 2 endpoints in 2 folders, 0 warnings"
        );
    }

    /// A schema that includes itself does not exhaust the stack, and wide
    /// ones that name each other do not multiply without end.
    #[test]
    fn schemas_that_name_themselves_end() {
        let doc = json!({"components": {"schemas": {
            "Loop": {"allOf": [{"$ref": "#/components/schemas/Loop"}]},
            "Wide": {"type": "object", "properties": (0..60)
                .map(|i| (format!("p{i}"), json!({"$ref": "#/components/schemas/Wide"})))
                .collect::<Map<_, _>>()},
        }}});
        let named = |name: &str| json!({"$ref": format!("#/components/schemas/{name}")});
        let (looped, wide) = (named("Loop"), named("Wide"));
        let doc = Doc::new(&doc);
        assert!(doc.example(&looped).is_object());
        assert!(doc.example(&wide).to_string().len() < 40 * MAX_VALUES);
    }
}
