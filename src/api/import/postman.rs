//! Postman collections v2.1 (SPEC 28). Scripts and tests are dropped with a
//! warning; auth values go to the keyring.

use serde_json::Value;

use super::{Imported, MAX_ENDPOINTS};
use crate::api::model::{
    ApiProject, Auth, Body, Endpoint, FormField, FormValue, Item, KeyLocation, KeyValue, Method,
    Variable, new_id,
};
use crate::api::secrets::auth_account;
use crate::api::url::{path_rows, query_from_url, url_with_query};

#[derive(Default)]
struct State {
    project: String,
    secrets: Vec<(String, String)>,
    warnings: Vec<String>,
    scripts: usize,
    count: usize,
}

fn str_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// A value that may be a number or a boolean.
fn text_of(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn disabled(value: &Value) -> bool {
    value.get("disabled").and_then(Value::as_bool) == Some(true)
}

fn rows(values: &[Value]) -> Vec<KeyValue> {
    values
        .iter()
        .map(|v| KeyValue {
            key: str_of(v, "key").to_owned(),
            value: text_of(v, "value"),
            enabled: !disabled(v),
        })
        .collect()
}

pub fn import(value: &Value) -> Result<Imported, String> {
    let info = value.get("info").ok_or("Not a Postman collection")?;
    let name = Some(str_of(info, "name"))
        .filter(|n| !n.is_empty())
        .unwrap_or("Imported");
    let mut project = ApiProject::new(name);
    let mut state = State {
        project: project.id.clone(),
        ..State::default()
    };
    project.variables = list(value, "variable")
        .iter()
        .filter(|v| !disabled(v) && !str_of(v, "key").is_empty())
        .map(|v| {
            let secret = str_of(v, "type") == "secret";
            let name = str_of(v, "key").to_owned();
            let value = text_of(v, "value");
            if secret && !value.is_empty() {
                state.secrets.push((
                    crate::api::vars::variable_account(&state.project, "project", &name),
                    value.clone(),
                ));
            }
            Variable {
                name,
                value: (!secret).then_some(value),
                secret,
            }
        })
        .collect();
    scripts(value, &mut state);
    let owner = project.id.clone();
    project.auth = match auth(value.get("auth"), &owner, &mut state) {
        Auth::Inherit => Auth::None,
        other => other,
    };
    project.items = items(list(value, "item"), &mut state);
    if state.scripts > 0 {
        state.warnings.push(format!(
            "{} scripts and tests were discarded",
            state.scripts
        ));
    }
    Ok(Imported {
        project,
        secrets: state.secrets,
        warnings: state.warnings,
    })
}

fn scripts(node: &Value, state: &mut State) {
    state.scripts += list(node, "event")
        .iter()
        .filter(|e| {
            let exec = e.pointer("/script/exec");
            match exec {
                Some(Value::Array(lines)) => lines
                    .iter()
                    .any(|l| l.as_str().is_some_and(|s| !s.trim().is_empty())),
                Some(Value::String(s)) => !s.trim().is_empty(),
                _ => false,
            }
        })
        .count();
}

fn items(nodes: &[Value], state: &mut State) -> Vec<Item> {
    let mut out = Vec::new();
    for node in nodes {
        scripts(node, state);
        let name = str_of(node, "name");
        if node.get("item").is_some() {
            let id = new_id("f");
            let auth = auth(node.get("auth"), &id, state);
            out.push(Item::Folder {
                id,
                name: name.to_owned(),
                auth,
                items: items(list(node, "item"), state),
            });
        } else if let Some(request) = node.get("request") {
            if state.count >= MAX_ENDPOINTS {
                if state.count == MAX_ENDPOINTS {
                    state
                        .warnings
                        .push(format!("Stopped at {MAX_ENDPOINTS} endpoints"));
                    state.count += 1;
                }
                continue;
            }
            state.count += 1;
            out.push(Item::Endpoint(Box::new(endpoint(name, request, state))));
        }
    }
    out
}

fn endpoint(name: &str, request: &Value, state: &mut State) -> Endpoint {
    let mut e = Endpoint::new(name);
    // A request can be just its URL.
    if let Some(url) = request.as_str() {
        e.url = url.to_owned();
        e.query = query_from_url(&e.url, &[]);
        e.path_params = path_rows(&e.url, &[]);
        return e;
    }
    let method = str_of(request, "method");
    e.method = Method::parse(method).unwrap_or_else(|| {
        if !method.is_empty() {
            state
                .warnings
                .push(format!("{name}: method {method} became GET"));
        }
        Method::Get
    });
    let url = request.get("url");
    e.url = match url {
        Some(Value::String(s)) => s.clone(),
        Some(u) => str_of(u, "raw").to_owned(),
        None => String::new(),
    };
    let query = url.map(|u| list(u, "query")).unwrap_or_default();
    if query.is_empty() {
        e.query = query_from_url(&e.url, &[]);
    } else {
        e.query = rows(query);
        e.url = url_with_query(&e.url, &e.query);
    }
    let known = url.map(|u| rows(list(u, "variable"))).unwrap_or_default();
    e.path_params = path_rows(&e.url, &known);
    e.headers = rows(list(request, "header"));
    let id = e.id.clone();
    e.auth = auth(request.get("auth"), &id, state);
    if let Some(body) = request.get("body").filter(|b| !disabled(b)) {
        e.body = body_of(name, body, &e.headers, state);
    }
    e
}

fn body_of(name: &str, body: &Value, headers: &[KeyValue], state: &mut State) -> Body {
    let content_type = headers
        .iter()
        .find(|h| h.enabled && h.key.eq_ignore_ascii_case("content-type"))
        .map(|h| h.value.clone());
    match str_of(body, "mode") {
        "raw" => {
            let text = str_of(body, "raw").to_owned();
            let language = body
                .pointer("/options/raw/language")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let json =
                language == "json" || content_type.as_deref().is_some_and(|c| c.contains("json"));
            if text.is_empty() {
                Body::None
            } else if json {
                Body::Json { text }
            } else {
                Body::Text {
                    text,
                    content_type: content_type.unwrap_or_else(|| {
                        match language {
                            "xml" => "application/xml",
                            "html" => "text/html",
                            "javascript" => "application/javascript",
                            _ => "text/plain",
                        }
                        .to_owned()
                    }),
                }
            }
        }
        "urlencoded" => Body::Urlencoded {
            fields: rows(list(body, "urlencoded")),
        },
        "formdata" => Body::FormData {
            fields: list(body, "formdata")
                .iter()
                .map(|f| {
                    let value = if str_of(f, "type") == "file" {
                        let src = match f.get("src") {
                            Some(Value::Array(list)) => {
                                list.first().and_then(Value::as_str).unwrap_or_default()
                            }
                            _ => str_of(f, "src"),
                        };
                        FormValue::File(src.into())
                    } else {
                        FormValue::Text(text_of(f, "value"))
                    };
                    FormField {
                        key: str_of(f, "key").to_owned(),
                        value,
                        enabled: !disabled(f),
                    }
                })
                .collect(),
        },
        "file" => Body::Binary {
            path: body
                .pointer("/file/src")
                .and_then(Value::as_str)
                .map(Into::into),
        },
        "" => Body::None,
        other => {
            state
                .warnings
                .push(format!("{name}: {other} bodies are not supported"));
            Body::None
        }
    }
}

/// The auth of a node; its secret is queued for the keyring.
fn auth(node: Option<&Value>, owner: &str, state: &mut State) -> Auth {
    let Some(node) = node.filter(|n| !n.is_null()) else {
        return Auth::Inherit;
    };
    let kind = str_of(node, "type");
    let field = |key: &str| {
        list(node, kind)
            .iter()
            .find(|f| str_of(f, "key") == key)
            .map(|f| text_of(f, "value"))
            .unwrap_or_default()
    };
    let (auth, secret) = match kind {
        "noauth" => (Auth::None, None),
        "bearer" => (Auth::Bearer, Some(field("token"))),
        "basic" => (
            Auth::Basic {
                username: field("username"),
            },
            Some(field("password")),
        ),
        "apikey" => {
            let location = if field("in") == "query" {
                KeyLocation::Query
            } else {
                KeyLocation::Header
            };
            (
                Auth::ApiKey {
                    name: field("key"),
                    location,
                },
                Some(field("value")),
            )
        }
        other => {
            state
                .warnings
                .push(format!("{other} auth is not supported"));
            (Auth::Inherit, None)
        }
    };
    if let (Some(name), Some(value)) = (auth.secret_field(), secret)
        && !value.is_empty()
    {
        state
            .secrets
            .push((auth_account(&state.project, owner, name), value));
    }
    auth
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixture() {
        let text = include_str!("../../../tests/fixtures/api/postman-v21.json");
        let got = crate::api::import::import(text).expect("imported");
        let p = &got.project;
        assert_eq!(p.name, "Shop");
        assert_eq!(p.variables[0].name, "baseUrl");
        assert_eq!(p.items.len(), 2);
        assert_eq!(p.endpoint_ids().len(), 5);
        let values: Vec<&str> = got.secrets.iter().map(|(_, v)| v.as_str()).collect();
        assert_eq!(values, ["collection-token", "admin-password", "k-123"]);
        let json = serde_json::to_string(p).expect("json");
        for secret in values {
            assert!(!json.contains(secret), "{secret} in the file");
        }
        assert!(got.warnings.iter().any(|w| w.contains("2 scripts")));
        assert_eq!(
            got.summary(),
            "Imported 5 endpoints in 2 folders, 1 warning"
        );
        let Item::Folder { items, auth, .. } = &p.items[0] else {
            panic!("a folder");
        };
        assert_eq!(*auth, Auth::Inherit);
        let Item::Endpoint(first) = &items[0] else {
            panic!("an endpoint");
        };
        assert_eq!(first.url, "{{baseUrl}}/users/:id?verbose=true");
        assert_eq!(first.path_params, [KeyValue::new("id", "7")]);
    }
}
