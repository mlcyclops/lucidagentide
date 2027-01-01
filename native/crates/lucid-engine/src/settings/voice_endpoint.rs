// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The portable voice-endpoint config (`harness/voice/voice_endpoint.ts`): a file or an upload names a speech service,
//! and nothing of it counts unless it fits the contract. It never carries a secret.

use lucid_session::util::{js_string, js_trim, len_utf16, slice_utf16};
use serde_json::{Map, Value, json};
use url::Url;

/// JSON keys that smell like credentials.
const SECRET_WORDS: [&str; 9] = [
    "token",
    "secret",
    "password",
    "passwd",
    "apikey",
    "api_key",
    "bearer",
    "credential",
    "private",
];

/// The first key at any depth that names a credential.
fn secret_key(value: &Value) -> Option<&str> {
    match value {
        Value::Array(all) => all.iter().find_map(secret_key),
        Value::Object(members) => members.iter().find_map(|(key, below)| {
            let small = key.to_ascii_lowercase();
            if SECRET_WORDS.iter().any(|w| small.contains(w)) {
                Some(&**key)
            } else {
                secret_key(below)
            }
        }),
        _ => None,
    }
}

/// `/^[a-z0-9][a-z0-9-]{0,63}$/`.
fn is_slug(id: &str) -> bool {
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    (1..=64).contains(&id.len())
        && id.bytes().next().is_some_and(plain)
        && id.bytes().all(|b| plain(b) || b == b'-')
}

/// The text at `key`, trimmed and cut, when there is any.
fn short(raw: &Map<String, Value>, key: &str, most: usize) -> Option<String> {
    let text = js_trim(raw.get(key)?.as_str()?);
    (!text.is_empty()).then(|| slice_utf16(text, most).to_owned())
}

fn named(raw: &Map<String, Value>, key: &str) -> String {
    raw.get(key).map_or_else(|| "missing".to_owned(), js_string)
}

fn address(raw: &Map<String, Value>) -> Result<String, String> {
    let text = raw.get("url").and_then(Value::as_str);
    let text = text.ok_or("url is required")?;
    let url =
        Url::parse(text).map_err(|_| format!("url does not parse ({})", slice_utf16(text, 80)))?;
    if !["http", "https"].contains(&url.scheme()) {
        return Err(format!("url must be http(s), got {}:", url.scheme()));
    }
    if !url.username().is_empty() || url.password().is_some_and(|p| !p.is_empty()) {
        return Err(
            "url must not embed credentials - secrets never travel in endpoint exports".to_owned(),
        );
    }
    let origin = url.origin().ascii_serialization();
    Ok(format!("{origin}{}", url.path().trim_end_matches('/')))
}

/// `parseVoiceEndpointConfig`: the config, or what is wrong with it, for the user.
pub(super) fn parse(raw: &Value) -> Result<Value, String> {
    let Value::Object(members) = raw else {
        return Err("not a JSON object".to_owned());
    };
    if let Some(key) = secret_key(raw) {
        return Err(format!(
            "refusing a config carrying a credential-like field (\"{key}\") - secrets never travel in endpoint exports"
        ));
    }
    let text = |key| members.get(key).and_then(Value::as_str);
    if text("kind") != Some("lucid-voice-endpoint") {
        return Err("not a lucid-voice-endpoint file".to_owned());
    }
    if members.get("version").and_then(Value::as_f64) != Some(1.0) {
        return Err(format!(
            "unsupported version ({}) - this LUCID understands version 1",
            named(members, "version")
        ));
    }
    let id = text("id")
        .filter(|id| is_slug(id))
        .ok_or("id must be a 1-64 char lowercase slug (a-z, 0-9, hyphen)")?;
    let label = text("label")
        .filter(|l| !js_trim(l).is_empty() && len_utf16(l) <= 80)
        .ok_or("label must be a non-empty string (max 80 chars)")?;
    if text("engine") != Some("dots-tts") {
        return Err(format!(
            "unsupported engine ({}) - this LUCID speaks dots-tts endpoints",
            named(members, "engine")
        ));
    }
    let mut config = json!({
        "kind": "lucid-voice-endpoint",
        "version": 1,
        "id": id,
        "label": js_trim(label),
        "engine": "dots-tts",
        "url": address(members)?,
    });
    if let Some(model) = short(members, "model", 120) {
        config["model"] = model.into();
    }
    match members.get("transport") {
        Some(Value::Object(given)) => {
            let kind = given.get("kind").and_then(Value::as_str);
            let kind = kind.filter(|k| ["direct", "ssh-forward", "https-proxy"].contains(k));
            let mut transport = json!({ "kind": kind.unwrap_or("direct") });
            for (key, most) in [("command", 500), ("note", 300)] {
                if let Some(text) = short(given, key, most) {
                    transport[key] = text.into();
                }
            }
            config["transport"] = transport;
        }
        Some(Value::Array(_)) => config["transport"] = json!({ "kind": "direct" }),
        _ => {}
    }
    if let Some(at @ Value::Number(_)) = members.get("exportedAt") {
        config["exportedAt"] = at.clone();
    }
    if let Some(source) = text("source").filter(|s| !s.is_empty()) {
        config["source"] = slice_utf16(source, 80).into();
    }
    Ok(config)
}
