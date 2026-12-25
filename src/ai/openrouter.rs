//! OpenRouter chat completions (SPEC 17). Every request carries only
//! `Authorization: Bearer <key>` and `X-Title: xlr8` (plus the body's
//! content type): no other header, no user data.

use std::time::Duration;

use serde_json::json;

use super::AiError;
use super::secret::ApiKey;
use crate::api::http::bundled_client_config;
use crate::extensions::hangup::Hangup;

pub const CHAT_URL: &str = "https://openrouter.ai/api/v1/chat/completions";
/// The app name OpenRouter shows in its dashboard.
pub const APP_TITLE: &str = "xlr8";
/// Time limit of a request (and of a silent stream).
pub const TIMEOUT: Duration = Duration::from_secs(60);

/// The body of Settings' «Test»: the smallest request that proves the key
/// and the model work.
pub fn test_body(model: &str) -> serde_json::Value {
    json!({
        "model": model,
        "messages": [{"role": "user", "content": "Reply with OK."}],
        "max_tokens": 1,
    })
}

/// A POST to [`CHAT_URL`] with the two headers.
pub fn chat_request(agent: &ureq::Agent, key: &ApiKey) -> ureq::Request {
    agent
        .post(CHAT_URL)
        .set("Authorization", &format!("Bearer {}", key.expose()))
        .set("X-Title", APP_TITLE)
}

/// A client whose requests `hangup` can end.
pub fn agent(hangup: &Hangup) -> Result<ureq::AgentBuilder, AiError> {
    let tls = bundled_client_config().map_err(AiError::Network)?;
    Ok(ureq::AgentBuilder::new().tls_connector(hangup.connector(tls)))
}

/// Settings' «Test»: answers the model that replied.
pub fn test(key: &ApiKey, model: &str, hangup: &Hangup) -> Result<String, AiError> {
    let agent = agent(hangup)?.timeout(TIMEOUT).build();
    let response = chat_request(&agent, key)
        .set("Content-Type", "application/json")
        .send_string(&test_body(model).to_string())
        .map_err(super::http_error)?;
    let text = response
        .into_string()
        .map_err(|err| AiError::Network(err.to_string()))?;
    let body: serde_json::Value =
        serde_json::from_str(&text).map_err(|err| AiError::Network(err.to_string()))?;
    if let Some(message) = super::error_message(&body.to_string()) {
        return Err(AiError::Http {
            status: 200,
            message,
        });
    }
    Ok(body
        .get("model")
        .and_then(serde_json::Value::as_str)
        .unwrap_or(model)
        .to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_test_request_is_minimal() {
        let body = test_body("openai/gpt-4o-mini");
        assert_eq!(body["model"], "openai/gpt-4o-mini");
        assert_eq!(body["max_tokens"], 1);
        assert_eq!(body["messages"].as_array().map(Vec::len), Some(1));
        assert_eq!(
            body.as_object().map(|o| o.len()),
            Some(3),
            "nothing else is sent"
        );
    }
}
