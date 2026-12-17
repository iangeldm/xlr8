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
