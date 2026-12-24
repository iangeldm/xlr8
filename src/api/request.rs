//! From an endpoint to the request on the wire (SPEC 28): variables, path
//! params, auth and body. Reads the keyring, so it runs on the request's
//! thread. In masked mode nothing is read and secrets stay as `{{name}}`
//! («Copy as cURL»).

use std::collections::BTreeSet;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use super::http::{Payload, Proxy, Request};
use super::model::{
    ApiProject, Auth, Body, Endpoint, FormValue, KeyLocation, KeyValue, ProjectLocalState,
};
use super::multipart::Part;
use super::secrets::{Secrets, auth_account, proxy_account};
use super::url::{encode, fill_path};
use super::vars::{Resolver, tokens};
use crate::config::ApiConfig;
use crate::project::env::EnvSource;

#[derive(Debug)]
pub struct Prepared {
    pub request: Request,
    /// The URL with the secrets as `{{name}}`: what the history stores.
    pub masked_url: String,
    /// `(name, value)` of every secret used, to redact what is stored.
    pub secrets: Vec<(String, String)>,
    /// Basic auth, for `-u` (masked mode only).
    pub basic: Option<(String, String)>,
}

/// Every text of an endpoint that may hold variables.
pub fn texts(endpoint: &Endpoint) -> Vec<&str> {
    let mut out = vec![endpoint.url.as_str()];
    fn rows<'a>(out: &mut Vec<&'a str>, rows: &'a [KeyValue]) {
        for r in rows.iter().filter(|r| r.enabled) {
            out.extend([r.key.as_str(), r.value.as_str()]);
        }
    }
    for table in [&endpoint.path_params, &endpoint.query, &endpoint.headers] {
        rows(&mut out, table);
    }
    match &endpoint.body {
        Body::None | Body::Binary { .. } => {}
        Body::Json { text } => out.push(text),
        Body::Text { text, content_type } => out.extend([text.as_str(), content_type.as_str()]),
        Body::Urlencoded { fields } => rows(&mut out, fields),
        Body::FormData { fields } => {
            for f in fields.iter().filter(|f| f.enabled) {
                out.push(&f.key);
                if let FormValue::Text(v) = &f.value {
                    out.push(v);
                }
            }
        }
    }
    out
}

/// The distinct names `endpoint` uses that nothing defines.
pub fn unresolved(endpoint: &Endpoint, vars: &Resolver) -> Vec<String> {
    let mut names = BTreeSet::new();
    for text in texts(endpoint) {
        names.extend(vars.unresolved(text).into_iter().map(|(_, n)| n.to_owned()));
    }
    if let Auth::Basic { username } = &endpoint.auth {
        names.extend(
            vars.unresolved(username)
                .into_iter()
                .map(|(_, n)| n.to_owned()),
        );
    }
    names.into_iter().collect()
}

struct Context<'a> {
    vars: Resolver,
    secrets: Option<&'a Secrets>,
    used: Vec<(String, String)>,
}

impl Context<'_> {
    fn text(&self, text: &str) -> String {
        if self.secrets.is_some() {
            self.vars.resolve(text)
        } else {
            self.vars.resolve_masked(text)
        }
    }

    /// A secret of the keyring, its variables resolved; `{{name}}` when
    /// masked.
    fn secret(&mut self, account: &str, name: &str) -> String {
        let Some(store) = self.secrets else {
            return format!("{{{{{name}}}}}");
        };
        let value = self.vars.resolve(&store.get(account).unwrap_or_default());
        self.used.push((name.to_owned(), value.clone()));
        value
    }
}

/// The variables the request of `endpoint` names, also in its auth and its
/// proxy, whose secrets may themselves be `{{variable}}`.
fn names(project: &ApiProject, endpoint: &Endpoint, store: &Secrets) -> BTreeSet<String> {
    let mut found: Vec<String> = texts(endpoint).into_iter().map(str::to_owned).collect();
    let (auth, owner, _) = project.effective_auth(&endpoint.id);
    if let Some(field) = auth.secret_field() {
        found.extend(store.get(&auth_account(&project.id, &owner, field)));
    }
    match auth {
        Auth::Basic { username } => found.push(username),
        Auth::ApiKey { name, .. } => found.push(name),
        Auth::Inherit | Auth::None | Auth::Bearer => {}
    }
    if let Some(proxy) = &project.proxy
        && !proxy.url.trim().is_empty()
    {
        found.push(proxy.url.clone());
        if proxy.username.as_deref().is_some_and(|u| !u.is_empty()) {
            found.extend(store.get(&proxy_account(&project.id)));
        }
    }
    found
        .iter()
        .flat_map(|text| tokens(text))
        .filter_map(|t| t.name.map(str::to_owned))
        .collect()
}

/// Builds the request of `endpoint_id`. `secrets == None` is masked mode.
pub fn prepare(
    project: &ApiProject,
    local: &ProjectLocalState,
    port: Option<u16>,
    endpoint_id: &str,
    config: &ApiConfig,
    secrets: Option<&Secrets>,
    env: Option<&EnvSource>,
) -> Result<Prepared, String> {
    let endpoint = project
        .endpoint(endpoint_id)
        .ok_or("The endpoint no longer exists")?;
    let mut cx = Context {
        vars: Resolver::new(project, local, port),
        secrets,
        used: Vec::new(),
    };
    if let Some(store) = secrets {
        // Only the secret variables this request names are read.
        let named = names(project, endpoint, store);
        // The `.env` values (SPEC 32): masked, `{{env.X}}` stays as written.
        if let Some(env) = env.filter(|_| named.iter().any(|n| n.starts_with("env."))) {
            for pair in env.pairs() {
                let name = format!("env.{}", pair.key);
                if named.contains(&name) {
                    let value = pair.value.0;
                    cx.vars.add_env(&pair.key, Some(value.clone()));
                    cx.used.push((name, value));
                }
            }
        }
        let wanted: Vec<(String, String)> = cx
            .vars
            .secrets()
            .filter(|(name, _)| named.contains(*name))
            .map(|(n, a)| (n.to_owned(), a.to_owned()))
            .collect();
        for (name, account) in wanted {
            if let Some(value) = store.get(&account) {
                cx.used.push((name.clone(), value.clone()));
                cx.vars.set_secret(&name, value);
            }
        }
    }

    let filled = fill_path(&endpoint.url, &endpoint.path_params, |v| cx.text(v));
    // A masked secret keeps its braces.
    let filled = filled.replace("%7B%7B", "{{").replace("%7D%7D", "}}");
    let url = cx.text(&filled);
    let masked_url = cx.vars.resolve_masked(&filled);
    let mut request = Request::new(endpoint.method, &url);
    for h in endpoint.headers.iter().filter(|h| h.enabled) {
        if !h.key.trim().is_empty() {
            request
                .headers
                .push((cx.text(h.key.trim()), cx.text(&h.value)));
        }
    }
    let mut masked_url = masked_url;
    let mut basic = None;
    let (auth, owner, _) = project.effective_auth(endpoint_id);
    match auth {
        Auth::Inherit | Auth::None => {}
        Auth::Bearer => {
            let token = cx.secret(&auth_account(&project.id, &owner, "token"), "token");
            if request.header("Authorization").is_none() {
                request
                    .headers
                    .push(("Authorization".to_owned(), format!("Bearer {token}")));
            }
        }
        Auth::Basic { username } => {
            let user = cx.text(&username);
            let password = cx.secret(&auth_account(&project.id, &owner, "password"), "password");
            if request.header("Authorization").is_none() {
                if secrets.is_some() {
                    let encoded = STANDARD.encode(format!("{user}:{password}"));
                    cx.used.push(("basic".to_owned(), encoded.clone()));
                    request
                        .headers
                        .push(("Authorization".to_owned(), format!("Basic {encoded}")));
                } else {
                    basic = Some((user, password));
                }
            }
        }
        Auth::ApiKey { name, location } => {
            let name = cx.text(&name);
            let key = cx.secret(&auth_account(&project.id, &owner, "key"), "key");
            match location {
                KeyLocation::Header => {
                    if request.header(&name).is_none() {
                        request.headers.push((name, key));
                    }
                }
                KeyLocation::Query => {
                    let masked = secrets.is_some();
                    let value = if masked { encode(&key) } else { key };
                    request.url = append_query(&request.url, &encode(&name), &value);
                    masked_url = append_query(&masked_url, &encode(&name), "{{key}}");
                    if secrets.is_some() {
                        cx.used.push(("key".to_owned(), value));
                    }
                }
            }
        }
    }

    let mut content_type = None;
    request.payload = match &endpoint.body {
        Body::None => Payload::None,
        Body::Json { text } => {
            content_type = Some("application/json".to_owned());
            Payload::Bytes(cx.text(text).into_bytes())
        }
        Body::Text {
            text,
            content_type: ct,
        } => {
            let ct = cx.text(ct);
            content_type = Some(if ct.trim().is_empty() {
                "text/plain".to_owned()
            } else {
                ct
            });
            Payload::Bytes(cx.text(text).into_bytes())
        }
        Body::Urlencoded { fields } => {
            content_type = Some("application/x-www-form-urlencoded".to_owned());
            let pairs: Vec<String> = fields
                .iter()
                .filter(|f| f.enabled && !(f.key.is_empty() && f.value.is_empty()))
                .map(|f| {
                    let (k, v) = (cx.text(&f.key), cx.text(&f.value));
                    if secrets.is_some() {
                        format!("{}={}", encode(&k), encode(&v))
                    } else {
                        format!("{k}={v}")
                    }
                })
                .collect();
            Payload::Bytes(pairs.join("&").into_bytes())
        }
        Body::FormData { fields } => Payload::Multipart(
            fields
                .iter()
                .filter(|f| f.enabled && !f.key.is_empty())
                .map(|f| match &f.value {
                    FormValue::Text(v) => Part::Text {
                        name: cx.text(&f.key),
                        value: cx.text(v),
                    },
                    FormValue::File(path) => Part::File {
                        name: cx.text(&f.key),
                        path: path.clone(),
                    },
                })
                .collect(),
        ),
        Body::Binary { path: None } => return Err("Choose a file for the body".to_owned()),
        Body::Binary { path: Some(path) } => {
            content_type = Some(super::multipart::mime(path).to_owned());
            Payload::File(path.clone())
        }
    };
    if let Some(ct) = content_type
        && request.header("Content-Type").is_none()
    {
        request.headers.push(("Content-Type".to_owned(), ct));
    }

    let options = &endpoint.options;
    request.timeout = Duration::from_secs(u64::from(
        options.timeout_secs.unwrap_or(config.timeout_secs).max(1),
    ));
    request.max_bytes = u64::from(
        options
            .max_response_mb
            .unwrap_or(config.max_response_mb)
            .max(1),
    ) << 20;
    request.follow_redirects = options.follow_redirects.unwrap_or(config.follow_redirects);
    request.max_redirects = options.max_redirects.unwrap_or(config.max_redirects);
    request.insecure_tls = options.insecure_tls;
    request.use_system_certs = config.use_system_certs;
    if let Some(proxy) = &project.proxy
        && !proxy.url.trim().is_empty()
    {
        let username = proxy.username.as_deref().filter(|u| !u.is_empty());
        let password = match (username, secrets) {
            (Some(_), Some(_)) => Some(cx.secret(&proxy_account(&project.id), "proxy_password")),
            _ => None,
        };
        request.proxy = Some(Proxy {
            url: cx.text(&proxy.url),
            username: username.map(str::to_owned),
            password,
        });
    }
    Ok(Prepared {
        request,
        masked_url,
        secrets: cx.used,
        basic,
    })
}

fn append_query(url: &str, name: &str, value: &str) -> String {
    let (rest, fragment) = url.split_at(url.find('#').unwrap_or(url.len()));
    let sep = if rest.contains('?') { '&' } else { '?' };
    format!("{rest}{sep}{name}={value}{fragment}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::model::{Environment, Item, Method, Variable};
    use crate::api::secrets::FakeVault;
    use crate::api::vars::{env_scope, variable_account};

    fn project() -> (ApiProject, ProjectLocalState, Secrets, String) {
        let mut p = ApiProject::new("x");
        p.auth = Auth::Bearer;
        let var = |name: &str, value: Option<&str>| Variable {
            name: name.to_owned(),
            value: value.map(str::to_owned),
            secret: value.is_none(),
        };
        p.environments = vec![Environment {
            id: "env_l".to_owned(),
            name: "local".to_owned(),
            variables: vec![
                var("baseUrl", Some("http://localhost:3000")),
                var("token", None),
            ],
        }];
        let mut e = Endpoint::new("user");
        e.method = Method::Post;
        e.url = "{{baseUrl}}/users/:id".to_owned();
        e.path_params = vec![KeyValue::new("id", "7")];
        e.body = Body::Json {
            text: "{\"t\":1}".to_owned(),
        };
        let id = e.id.clone();
        p.items.push(Item::Endpoint(Box::new(e)));
        let local = ProjectLocalState {
            active_environment: Some("env_l".to_owned()),
            ..ProjectLocalState::default()
        };
        let secrets = Secrets::new(FakeVault::default());
        secrets.set(
            &variable_account(&p.id, &env_scope("env_l"), "token"),
            "tok-123456",
        );
        secrets.set(&auth_account(&p.id, &p.id, "token"), "{{token}}");
        (p, local, secrets, id)
    }

    /// `{{env.X}}` (SPEC 32): the value goes out, what is kept holds the
    /// name.
    #[test]
    fn env_values_are_sent_and_never_kept() {
        let dir = std::env::temp_dir().join(format!("xlr8-req-env-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(".env"), "TOKEN=s3cret\nOTHER=x").unwrap();
        let env = EnvSource {
            cwd: dir.clone(),
            root: dir.clone(),
            recents: None,
        };
        let (mut p, local, secrets, id) = project();
        for item in &mut p.items {
            if let Item::Endpoint(e) = item {
                e.url = "http://localhost/a?k={{env.TOKEN}}".to_owned();
                e.path_params = Vec::new();
            }
        }
        let config = ApiConfig::default();
        let sent = prepare(&p, &local, None, &id, &config, Some(&secrets), Some(&env)).unwrap();
        assert_eq!(sent.request.url, "http://localhost/a?k=s3cret");
        assert_eq!(sent.masked_url, "http://localhost/a?k={{env.TOKEN}}");
        assert!(sent.secrets.iter().any(|(_, v)| v == "s3cret"));
        assert!(
            !sent.secrets.iter().any(|(_, v)| v == "x"),
            "only the named"
        );
        // Also in the auth, which keeps its secret in the keyring.
        secrets.set(&auth_account(&p.id, &p.id, "token"), "{{env.TOKEN}}");
        let sent = prepare(&p, &local, None, &id, &config, Some(&secrets), Some(&env)).unwrap();
        assert_eq!(sent.request.header("authorization"), Some("Bearer s3cret"));
        let copied = prepare(&p, &local, None, &id, &config, None, Some(&env)).unwrap();
        assert_eq!(copied.request.url, "http://localhost/a?k={{env.TOKEN}}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolves_url_auth_and_body() {
        let (p, local, secrets, id) = project();
        let config = ApiConfig::default();
        let sent = prepare(&p, &local, None, &id, &config, Some(&secrets), None).expect("prepared");
        assert_eq!(sent.request.url, "http://localhost:3000/users/7");
        assert_eq!(
            sent.request.header("authorization"),
            Some("Bearer tok-123456")
        );
        assert_eq!(
            sent.request.header("content-type"),
            Some("application/json")
        );
        assert!(sent.secrets.iter().any(|(_, v)| v == "tok-123456"));
        let masked = prepare(&p, &local, None, &id, &config, None, None).expect("masked");
        assert_eq!(
            masked.request.header("authorization"),
            Some("Bearer {{token}}")
        );
    }

    #[test]
    fn api_keys_in_the_query_and_basic() {
        let (mut p, local, secrets, id) = project();
        let config = ApiConfig::default();
        p.endpoint_mut(&id).expect("e").auth = Auth::ApiKey {
            name: "api_key".to_owned(),
            location: KeyLocation::Query,
        };
        secrets.set(&auth_account(&p.id, &id, "key"), "k y");
        let sent = prepare(&p, &local, None, &id, &config, Some(&secrets), None).expect("prepared");
        assert!(sent.request.url.ends_with("/users/7?api_key=k%20y"));
        assert!(sent.masked_url.ends_with("?api_key={{key}}"));
        p.endpoint_mut(&id).expect("e").auth = Auth::Basic {
            username: "u".to_owned(),
        };
        secrets.set(&auth_account(&p.id, &id, "password"), "pw");
        let sent = prepare(&p, &local, None, &id, &config, Some(&secrets), None).expect("prepared");
        assert_eq!(sent.request.header("authorization"), Some("Basic dTpwdw=="));
        assert!(sent.secrets.iter().any(|(_, v)| v == "dTpwdw=="));
    }
}
