//! The OpenRouter model list (SPEC 17): `GET /api/v1/models` (no key, no
//! headers about the user), cached 24 h in `openrouter_models.json` in the
//! data directory. A fresh cache answers without a request; a failed
//! download falls back to an old cache.

use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::AiError;
use crate::extensions::hangup::Hangup;

pub const MODELS_URL: &str = "https://openrouter.ai/api/v1/models";
/// Cache file name in the data directory.
pub const CACHE_FILE: &str = "openrouter_models.json";
/// Format version of the cache.
pub const CACHE_VERSION: u32 = 1;
/// How long the cache is used without asking again.
pub const CACHE_TTL_SECS: i64 = 24 * 60 * 60;
/// Time limit of the download.
const TIMEOUT: Duration = Duration::from_secs(60);

/// A model the picker lists.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub context_length: u32,
    /// US dollars per million input tokens.
    pub prompt_per_mtok: f64,
    /// US dollars per million output tokens.
    pub completion_per_mtok: f64,
}

/// `openrouter_models.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelCache {
    pub version: u32,
    /// Unix seconds of the download.
    pub fetched_at: i64,
    pub models: Vec<ModelInfo>,
}

/// A price per token as OpenRouter writes it (`"0.000003"`, a number, or
/// `"-1"` for a variable price) → per million tokens (0 when unknown).
fn per_mtok(value: Option<&Value>) -> f64 {
    let per_token = match value {
        Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
        Some(Value::Number(n)) => n.as_f64(),
        _ => None,
    };
    per_token
        .filter(|p| *p >= 0.0)
        .map_or(0.0, |p| p * 1_000_000.0)
}

/// Variant of a model that only OpenRouter's batch API serves (404 in chat).
const BATCH_VARIANT: &str = "batch";

/// A `:batch` id without its variant; `None` for every other id.
fn batch_base(id: &str) -> Option<&str> {
    let (base, variant) = id.trim().rsplit_once(':')?;
    variant.eq_ignore_ascii_case(BATCH_VARIANT).then_some(base)
}

/// Whether the chat endpoint serves `id` (SPEC 39). Only `:batch` is left
/// out: `:free`, `:tee` and variants yet to come work.
pub fn is_chat_model(id: &str) -> bool {
    batch_base(id).is_none()
}

/// A configured model that chat does not serve: what to tell the user, and
/// the id to use instead.
pub fn batch_notice(id: &str) -> Option<(String, String)> {
    let base = batch_base(id)?;
    Some((
        format!(
            "`{}` only works with OpenRouter's batch API. Use `{base}` instead.",
            id.trim()
        ),
        base.to_owned(),
    ))
}

/// The chat models of an OpenRouter `/models` answer, sorted by id. Unknown
/// fields are ignored; entries without an id are skipped.
pub fn parse_models(json: &str) -> Result<Vec<ModelInfo>, AiError> {
    let root: Value = serde_json::from_str(json)
        .map_err(|err| AiError::Network(format!("unexpected answer from OpenRouter: {err}")))?;
    let data = root
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| AiError::Network("unexpected answer from OpenRouter: no data".to_owned()))?;
    let mut models: Vec<ModelInfo> = data
        .iter()
        .filter_map(|m| {
            let id = m.get("id")?.as_str()?.trim();
            if id.is_empty() || !is_chat_model(id) {
                return None;
            }
            let pricing = m.get("pricing");
            Some(ModelInfo {
                id: id.to_owned(),
                name: m
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(id)
                    .to_owned(),
                context_length: m
                    .get("context_length")
                    .and_then(Value::as_u64)
                    .map_or(0, |c| u32::try_from(c).unwrap_or(u32::MAX)),
                prompt_per_mtok: per_mtok(pricing.and_then(|p| p.get("prompt"))),
                completion_per_mtok: per_mtok(pricing.and_then(|p| p.get("completion"))),
            })
        })
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    models.dedup_by(|a, b| a.id == b.id);
    Ok(models)
}

/// The cache at `path`, whatever its age (`None`: missing, unreadable or
/// another version). Models that chat does not serve are left out: older
/// versions saved them.
pub fn read_cache(path: &Path) -> Option<ModelCache> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut cache: ModelCache = serde_json::from_str(&text).ok()?;
    cache.models.retain(|m| is_chat_model(&m.id));
    (cache.version == CACHE_VERSION).then_some(cache)
}

/// Writes the cache (through a temporary file, so a crash never leaves
/// half a file).
pub fn write_cache(path: &Path, cache: &ModelCache) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_string(cache).map_err(std::io::Error::other)?;
    crate::config::init::write_atomic(path, text.as_bytes())
}

/// The model list: the cache when younger than 24 h (and not `force`),
/// else `fetch` (then cached); a failed fetch falls back to an old cache.
/// Answers the models and whether they came from the cache.
pub fn load_models(
    cache_path: &Path,
    now: i64,
    force: bool,
    fetch: impl FnOnce() -> Result<Vec<ModelInfo>, AiError>,
) -> Result<(Vec<ModelInfo>, bool), AiError> {
    let cached = read_cache(cache_path);
    if !force
        && let Some(cache) = &cached
        && (0..CACHE_TTL_SECS).contains(&(now - cache.fetched_at))
    {
        return Ok((cache.models.clone(), true));
    }
    match fetch() {
        Ok(models) => {
            let cache = ModelCache {
                version: CACHE_VERSION,
                fetched_at: now,
                models,
            };
            if let Err(err) = write_cache(cache_path, &cache) {
                log::warn!("ai: cannot write {}: {err}", cache_path.display());
            }
            Ok((cache.models, false))
        }
        Err(err) => match cached {
            Some(cache) => {
                log::info!("ai: model list download failed ({err:?}); using the old cache");
                Ok((cache.models, true))
            }
            None => Err(err),
        },
    }
}

/// Downloads the list from OpenRouter (no key; the user agent is the
/// HTTP client's).
pub fn fetch_models(hangup: &Hangup) -> Result<Vec<ModelInfo>, AiError> {
    let agent = super::openrouter::agent(hangup)?.timeout(TIMEOUT).build();
    let response = agent.get(MODELS_URL).call().map_err(super::http_error)?;
    let text = response
        .into_string()
        .map_err(|err| AiError::Network(err.to_string()))?;
    parse_models(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"{
        "data": [
            {"id": "openai/gpt-4o-mini", "name": "OpenAI: GPT-4o-mini",
             "context_length": 128000,
             "pricing": {"prompt": "0.00000015", "completion": "0.0000006"},
             "architecture": {"modality": "text->text"}},
            {"id": "anthropic/claude-x", "name": "Anthropic: Claude X",
             "context_length": 200000,
             "pricing": {"prompt": "0.000003", "completion": "0.000015"}},
            {"id": "meta/free:free", "context_length": 8192,
             "pricing": {"prompt": "0", "completion": "-1"}},
            {"name": "no id"}
        ]
    }"#;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("xlr8-ai-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join(CACHE_FILE)
    }

    #[test]
    fn parses_ids_names_context_and_prices_per_million() {
        let models = parse_models(FIXTURE).expect("parse");
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            ["anthropic/claude-x", "meta/free:free", "openai/gpt-4o-mini"]
        );
        let mini = &models[2];
        assert_eq!(mini.name, "OpenAI: GPT-4o-mini");
        assert_eq!(mini.context_length, 128_000);
        assert!((mini.prompt_per_mtok - 0.15).abs() < 1e-9);
        assert!((mini.completion_per_mtok - 0.6).abs() < 1e-9);
        let free = &models[1];
        assert_eq!(free.name, "meta/free:free", "no name: the id");
        assert_eq!((free.prompt_per_mtok, free.completion_per_mtok), (0.0, 0.0));
        assert!(parse_models("{}").is_err());
        assert!(parse_models("not json").is_err());
    }

    #[test]
    fn a_fresh_cache_answers_without_a_request() {
        let path = temp("fresh");
        let now = 1_000_000;
        let (models, cached) =
            load_models(&path, now, false, || parse_models(FIXTURE)).expect("download");
        assert!(!cached);
        assert_eq!(models.len(), 3);
        assert_eq!(read_cache(&path).expect("written").fetched_at, now);

        // Within 24 h: no fetch.
        let (again, cached) = load_models(&path, now + CACHE_TTL_SECS - 1, false, || {
            panic!("no request with a fresh cache")
        })
        .expect("cache");
        assert!(cached);
        assert_eq!(again, models);

        // Older (or forced): fetched again.
        let (_, cached) =
            load_models(&path, now + CACHE_TTL_SECS, false, || Ok(Vec::new())).expect("old");
        assert!(!cached);
        let (_, cached) =
            load_models(&path, now + CACHE_TTL_SECS, true, || Ok(Vec::new())).expect("forced");
        assert!(!cached);
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn a_failed_download_uses_an_old_cache_and_other_versions_are_ignored() {
        let path = temp("stale");
        let models = parse_models(FIXTURE).expect("parse");
        write_cache(
            &path,
            &ModelCache {
                version: CACHE_VERSION,
                fetched_at: 0,
                models: models.clone(),
            },
        )
        .expect("write");
        let (got, cached) = load_models(&path, CACHE_TTL_SECS * 10, false, || {
            Err(AiError::Network("offline".to_owned()))
        })
        .expect("stale cache");
        assert!(cached);
        assert_eq!(got, models);

        std::fs::write(&path, r#"{"version": 99, "fetched_at": 0, "models": []}"#).expect("write");
        assert!(read_cache(&path).is_none());
        let err = load_models(&path, 0, false, || Err(AiError::Timeout)).expect_err("no cache");
        assert_eq!(err, AiError::Timeout);
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn batch_models_are_left_out_of_the_answer_and_of_a_saved_cache() {
        let json = r#"{"data": [
            {"id": "a/x"}, {"id": "a/x:batch"}, {"id": "a/x:free"},
            {"id": "a/x:tee"}, {"id": "a/batch"}
        ]}"#;
        let ids =
            |models: &[ModelInfo]| -> Vec<String> { models.iter().map(|m| m.id.clone()).collect() };
        let kept = ["a/batch", "a/x", "a/x:free", "a/x:tee"];
        let models = parse_models(json).expect("parse");
        assert_eq!(ids(&models), kept);

        // A recent cache of an older version: clean, and with no download.
        let path = temp("batch");
        let mut saved = models.clone();
        saved.push(ModelInfo {
            id: "a/x:batch".to_owned(),
            ..models[0].clone()
        });
        write_cache(
            &path,
            &ModelCache {
                version: CACHE_VERSION,
                fetched_at: 1000,
                models: saved,
            },
        )
        .expect("write");
        let (got, cached) =
            load_models(&path, 1001, false, || panic!("no download")).expect("cache");
        assert!(cached);
        assert_eq!(ids(&got), kept);
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn a_batch_model_says_which_one_to_use() {
        let (text, base) = batch_notice("anthropic/claude-haiku-5.5:batch").expect("notice");
        assert_eq!(base, "anthropic/claude-haiku-5.5");
        assert_eq!(
            text,
            "`anthropic/claude-haiku-5.5:batch` only works with OpenRouter's batch API. \
             Use `anthropic/claude-haiku-5.5` instead."
        );
        for id in ["", "a/x", "a/x:free", "a/batch"] {
            assert_eq!(batch_notice(id), None, "{id}");
        }
    }
}
