//! One request on its `api-req-N` thread (SPEC 28): secrets, the exchange,
//! formatting the answer, captures and the history entry. Nothing here runs
//! on the UI thread.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

use super::capture;
use super::http::{self, Response, Roots};
use super::model::{ApiProject, HistoryEntry, ProjectLocalState};
use super::request::{Prepared, prepare};
use super::secrets::{NO_KEYRING, Secrets};
use super::vars::{PROJECT_SCOPE, env_scope, variable_account};
use super::{ApiEvent, Sink, format, history};
use crate::config::ApiConfig;
use crate::files::document::is_binary;
use crate::ui::api::window::ResponseInfo;

/// Everything a request needs, owned by its thread.
pub struct Job {
    pub id: u64,
    pub project: ApiProject,
    pub local: ProjectLocalState,
    pub port: Option<u16>,
    pub endpoint: String,
    pub config: ApiConfig,
    pub secrets: Secrets,
    /// The `.env` of `{{env.X}}` (SPEC 32).
    pub env: Option<crate::project::env::EnvSource>,
    pub roots: Roots,
    pub cancel: Arc<AtomicBool>,
    /// «Save full to file».
    pub save_to: Option<std::path::PathBuf>,
}

/// What a finished request leaves.
#[derive(Debug)]
pub struct Outcome {
    pub info: Box<ResponseInfo>,
    /// Captured values of plain variables: `(scope, name, value)`, for the
    /// local state.
    pub captured: Vec<(String, String, String)>,
    pub history: HistoryEntry,
    /// The file the body was saved to.
    pub saved: Option<std::path::PathBuf>,
}

pub fn run(job: &Job, sink: &Sink) -> Result<Outcome, String> {
    let secrets = &job.secrets;
    sink(ApiEvent::Stage {
        id: job.id,
        keyring: true,
    });
    let mut prepared = prepare(
        &job.project,
        &job.local,
        job.port,
        &job.endpoint,
        &job.config,
        Some(secrets),
        job.env.as_ref(),
    )?;
    sink(ApiEvent::Stage {
        id: job.id,
        keyring: false,
    });
    prepared.request.save_to = job.save_to.clone();
    let response =
        http::send(&prepared.request, &job.cancel, &job.roots).map_err(|err| err.to_string())?;
    Ok(finish(job, &prepared, response, sink))
}

fn finish(job: &Job, prepared: &Prepared, response: Response, sink: &Sink) -> Outcome {
    let endpoint = job.project.endpoint(&job.endpoint);
    let mut secrets = prepared.secrets.clone();
    let mut captured = Vec::new();
    let mut shown = Vec::new();
    if let Some(e) = endpoint
        && (200..300).contains(&response.status)
    {
        let env = job
            .local
            .active_environment
            .as_deref()
            .and_then(|id| job.project.environment(id));
        let (scope, variables) = match env {
            Some(env) => (env_scope(&env.id), &env.variables),
            None => (PROJECT_SCOPE.to_owned(), &job.project.variables),
        };
        for found in capture::apply(&e.captures, &response.body, &response.headers) {
            let name = found.variable;
            match found.value {
                Ok(value) => {
                    if variables.iter().any(|v| v.name == name && v.secret) {
                        let account = variable_account(&job.project.id, &scope, &name);
                        if !job.secrets.set(&account, &value) {
                            sink(ApiEvent::Toast {
                                error: true,
                                text: NO_KEYRING.to_owned(),
                            });
                        }
                        secrets.push((name.clone(), value));
                        shown.push((name, Ok("••••".to_owned())));
                    } else {
                        captured.push((scope.clone(), name.clone(), value.clone()));
                        shown.push((name, Ok(value)));
                    }
                }
                Err(why) => shown.push((name, Err(why))),
            }
        }
    }

    let content_type = response
        .header("content-type")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let media = content_type.split(';').next().unwrap_or_default().trim();
    let head = &response.body[..response.body.len().min(8192)];
    let binary = !head.is_empty()
        && (is_binary(head)
            || media.starts_with("image/") && media != "image/svg+xml"
            || media.starts_with("audio/")
            || media.starts_with("video/")
            || media == "application/pdf"
            || media == "application/zip");
    let (text, language) = if binary {
        (String::new(), "txt")
    } else {
        shown_text(&response.body, media)
    };
    let max_mb = (prepared.request.max_bytes >> 20) as u32;
    let elapsed_ms = u32::try_from(response.elapsed.as_millis()).unwrap_or(u32::MAX);
    let (body, body_truncated) = history::body(&response.body, &secrets);
    let entry = HistoryEntry {
        at_unix_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64),
        method: prepared.request.method,
        url: history::redact(&prepared.masked_url, &secrets),
        status: response.status,
        elapsed_ms,
        size_bytes: response.size,
        headers: history::headers(&response.headers, &secrets),
        body,
        body_truncated: body_truncated || response.truncated,
        insecure_tls: prepared.request.insecure_tls,
    };
    let info = Box::new(ResponseInfo {
        status: response.status,
        status_text: response.status_text,
        elapsed_ms,
        size: response.size,
        truncated_at: response.truncated.then_some(max_mb),
        redirects: response.redirects,
        headers: response.headers,
        insecure_tls: prepared.request.insecure_tls,
        binary: binary.then(|| {
            if media.is_empty() {
                "application/octet-stream".to_owned()
            } else {
                media.to_owned()
            }
        }),
        raw: Arc::new(response.body),
        text: Arc::from(text),
        language,
        captures: shown,
        from_history: false,
    });
    Outcome {
        info,
        captured,
        history: entry,
        saved: job.save_to.clone(),
    }
}

/// The text to show and its language; JSON comes formatted.
pub fn shown_text(body: &[u8], media: &str) -> (String, &'static str) {
    let text = String::from_utf8_lossy(body);
    let starts_json = matches!(text.trim_start().chars().next(), Some('{' | '['));
    if media.ends_with("json") || media.is_empty() && starts_json {
        match format::json(&text) {
            Some(pretty) => (pretty, "json"),
            // Truncated or not really JSON.
            None => (text.into_owned(), "json"),
        }
    } else if media.ends_with("xml") {
        (text.into_owned(), "xml")
    } else if media.ends_with("html") {
        (text.into_owned(), "html")
    } else if starts_json {
        match format::json(&text) {
            Some(pretty) => (pretty, "json"),
            None => (text.into_owned(), "txt"),
        }
    } else {
        (text.into_owned(), "txt")
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::path::Path;

    use super::*;
    use crate::api::model::{Auth, Capture, Endpoint, Environment, Item, KeyLocation, Variable};
    use crate::api::secrets::{FakeVault, auth_account};
    use crate::api::store::{self, Store, TempDir};

    /// Every file under `dir`, gzip ones unpacked.
    fn contents(dir: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("dir").flatten() {
            let path = entry.path();
            if path.is_dir() {
                contents(&path, out);
                continue;
            }
            let bytes = std::fs::read(&path).expect("file");
            let mut text = String::new();
            if path.extension().is_some_and(|e| e == "gz") {
                flate2::read::GzDecoder::new(bytes.as_slice())
                    .read_to_string(&mut text)
                    .expect("gzip");
            } else {
                text = String::from_utf8_lossy(&bytes).into_owned();
            }
            out.push(text);
        }
    }

    #[test]
    fn no_file_ever_holds_a_secret() {
        // A server that echoes the whole request, headers included.
        let base = http::test_server(|head, _, stream| {
            let body = serde_json::json!({ "head": head, "token": "fresh-captured-token" });
            let body = body.to_string();
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
                 Set-Cookie: s=1\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        });
        let dir = TempDir::new("secrets");
        let store = Store::new(&dir.0);
        let secrets = Secrets::new(FakeVault::default());
        let mut project = ApiProject::new("x");
        project.environments.push(Environment {
            id: "env_1".to_owned(),
            name: "local".to_owned(),
            variables: ["hidden", "token"]
                .into_iter()
                .map(|name| Variable {
                    name: name.to_owned(),
                    value: None,
                    secret: true,
                })
                .collect(),
        });
        secrets.set(
            &variable_account(&project.id, "env:env_1", "hidden"),
            "variable-secret-value",
        );
        let local = ProjectLocalState {
            active_environment: Some("env_1".to_owned()),
            ..ProjectLocalState::default()
        };
        let auths = [
            (Auth::Bearer, "token", "bearer-secret-value"),
            (
                Auth::Basic {
                    username: "u".to_owned(),
                },
                "password",
                "basic-secret-value",
            ),
            (
                Auth::ApiKey {
                    name: "k".to_owned(),
                    location: KeyLocation::Query,
                },
                "key",
                "apikey-secret-value",
            ),
        ];
        let mut ids = Vec::new();
        for (auth, field, value) in auths {
            let mut e = Endpoint::new(field);
            e.url = format!("{base}/?v={{{{hidden}}}}");
            e.auth = auth;
            e.captures.push(Capture {
                variable: "token".to_owned(),
                source: "$.token".to_owned(),
            });
            secrets.set(&auth_account(&project.id, &e.id, field), value);
            ids.push(e.id.clone());
            project.items.push(Item::Endpoint(Box::new(e)));
        }
        let file = store.new_local_path(&project.id);
        store::save(&file, &project).expect("save");
        let saved = std::fs::read(&file).expect("project");
        let sink: Sink = Arc::new(|_| {});
        for (n, id) in ids.iter().enumerate() {
            let job = Job {
                env: None,
                id: n as u64,
                project: project.clone(),
                local: local.clone(),
                port: None,
                endpoint: id.clone(),
                config: ApiConfig::default(),
                secrets: secrets.clone(),
                roots: Roots::default(),
                cancel: Arc::default(),
                save_to: None,
            };
            let outcome = run(&job, &sink).expect("sent");
            assert!(outcome.captured.is_empty(), "a secret went to the state");
            history::push(&store.history_dir(&project.id), id, outcome.history, 20)
                .expect("history");
        }
        store
            .save_local_state(&project.id, &local)
            .expect("local state");
        assert_eq!(std::fs::read(&file).expect("project"), saved);
        let mut files = Vec::new();
        contents(&dir.0, &mut files);
        assert_eq!(files.len(), 5, "project, state and three histories");
        for secret in [
            "variable-secret-value",
            "bearer-secret-value",
            "basic-secret-value",
            "apikey-secret-value",
            "fresh-captured-token",
            "dTpiYXNpYy1zZWNyZXQtdmFsdWU=",
        ] {
            assert!(files.iter().all(|f| !f.contains(secret)), "{secret}");
        }
    }
}
