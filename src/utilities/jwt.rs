//! Decode JWT: header and payload. The signature is never verified.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::{OutputRow, json, row, time};

pub fn decode(text: &str, now: i64, offset: &dyn Fn(i64) -> i32) -> Result<Vec<OutputRow>, String> {
    let token = text.trim();
    let token = token.strip_prefix("Bearer ").unwrap_or(token).trim();
    let parts: Vec<&str> = token.split('.').collect();
    let [header, payload, _signature] = parts[..] else {
        return Err("Not a JWT: it needs three parts separated by dots".to_owned());
    };
    let part = |name: &str, text: &str| {
        let bytes = URL_SAFE_NO_PAD
            .decode(text.trim_end_matches('='))
            .map_err(|_| format!("The {name} is not Base64"))?;
        let text = String::from_utf8(bytes).map_err(|_| format!("The {name} is not text"))?;
        json::check(&text).map_err(|err| format!("The {name} is not JSON: {err}"))?;
        Ok::<_, String>(text)
    };
    let header = part("header", header)?;
    let payload = part("payload", payload)?;
    let mut rows = vec![
        row("Signature", "Signature not verified"),
        row("Header", json::spaced(&header, true)),
        row("Payload", json::spaced(&payload, true)),
    ];
    let claims: serde_json::Value = serde_json::from_str(&payload).unwrap_or_default();
    for (claim, label) in [
        ("iat", "Issued at"),
        ("nbf", "Not before"),
        ("exp", "Expires"),
    ] {
        let Some(at) = claims.get(claim).and_then(serde_json::Value::as_f64) else {
            continue;
        };
        let at = at as i64;
        let Some(date) = time::local(at, offset(at)) else {
            continue;
        };
        let state = match claim {
            "exp" if at <= now => " (expired)",
            "exp" => " (not expired)",
            "nbf" if at > now => " (not valid yet)",
            _ => "",
        };
        rows.push(row(label, format!("{date}{state}")));
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_expired_token_shows_its_content_and_says_so() {
        let encode = |text: &str| URL_SAFE_NO_PAD.encode(text);
        let token = format!(
            "Bearer {}.{}.sig",
            encode(r#"{"alg":"HS256"}"#),
            encode(r#"{"sub":"1","exp":1000}"#)
        );
        let rows = decode(&token, 2000, &|_| 0).expect("jwt");
        assert_eq!(rows[0].value, "Signature not verified");
        assert!(rows[2].value.contains("\"sub\": \"1\""));
        assert_eq!(rows[3].label, "Expires");
        assert_eq!(rows[3].value, "1970-01-01 00:16:40 +00:00 (expired)");
        assert!(decode("a.b", 0, &|_| 0).is_err());
        assert!(decode("a.b.c", 0, &|_| 0).is_err());
    }
}
