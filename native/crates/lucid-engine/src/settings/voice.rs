// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `/api/voice-settings` and `/api/voice/endpoints*`: which programs listen and speak, and the speech services the user
//! has imported.

use std::path::PathBuf;

use lucid_media::voice_flags::{
    ReadAloudFlags, ReadAloudPatch, apply_read_aloud_patch, effective_read_aloud,
    touches_read_aloud,
};
use lucid_session::util::{js_number, js_trim, truthy};
use lucid_settings::change::Object;
use serde_json::{Value, json};

use super::{Asked, Routed, SettingsGroup, Stop, done, list, or, refused, text, voice_endpoint};

/// How many imported endpoints are kept, the newest first.
const ENDPOINTS: usize = 20;
const FAVORITES: usize = 100;

fn listens(engine: &str) -> bool {
    ["elevenlabs", "whisper", "whistle"].contains(&engine)
}

/// The read-aloud flags that `from` holds. One that is there and not `true` is off.
fn flags(from: &Object) -> ReadAloudPatch {
    let flag = |key: &str| from.get(key).map(|v| *v == Value::Bool(true));
    ReadAloudPatch {
        tts_auto_speak: flag("ttsAutoSpeak"),
        tts_conversation: flag("ttsConversation"),
        tts_digest: flag("ttsDigest"),
    }
}

/// The text at `key` when it is there and not empty.
fn some_text<'a>(values: &'a Object, key: &str) -> Option<&'a str> {
    values
        .get(key)
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
}

/// `voiceSettings()`.
fn view(group: &SettingsGroup, values: &Object) -> Value {
    let engine = or(values, "ttsProvider", json!("elevenlabs"));
    let speaks = engine.as_str().unwrap_or_default();
    // Remembered per engine. The one of old was ElevenLabs'.
    let voice = values
        .get("ttsVoices")
        .and_then(|all| all.get(speaks))
        .filter(|v| !v.is_null())
        .cloned();
    let voice = voice.unwrap_or_else(|| {
        if speaks == "elevenlabs" {
            or(values, "ttsVoice", json!(""))
        } else {
            json!("")
        }
    });
    let read_aloud = effective_read_aloud(&flags(values));
    let address = |key: &str, variable: &str, usual: &'static str| -> Value {
        let named = some_text(values, key).or_else(|| group.env(variable));
        named.unwrap_or(usual).into()
    };
    let model = group
        .env("LUCID_DOTS_TTS_MODEL")
        .or_else(|| some_text(values, "dotsTtsModel"));
    json!({
        "sttProvider": some_text(values, "sttProvider").filter(|e| listens(e)).unwrap_or("whisper"),
        "sttUrl": address("sttUrl", "LUCID_STT_URL", "http://localhost:9000"),
        "ttsProvider": engine,
        "ttsVoice": voice,
        "ttsVoiceFavorites": list(values, "ttsVoiceFavorites"),
        "ttsAutoSpeak": read_aloud.tts_auto_speak,
        "ttsConversation": read_aloud.tts_conversation,
        "dotsTtsUrl": address("dotsTtsUrl", "LUCID_DOTS_TTS_URL", "http://127.0.0.1:8084"),
        "ttsDigest": read_aloud.tts_digest && read_aloud.tts_auto_speak,
        "ttsReadAloudChosen": values.get("ttsReadAloudChosen") == Some(&Value::Bool(true)),
        "voiceEndpoints": list(values, "voiceEndpoints"),
        "activeVoiceEndpointId": or(values, "activeVoiceEndpointId", json!("")),
        "dotsTtsModel": model.unwrap_or("rednote-hilab/dots.tts-soar"),
    })
}

/// Sets `key` to the trimmed text `patch` has for it, and removes it when that is empty.
fn set_address(values: &mut Object, patch: &Object, key: &str) -> Result<(), Stop> {
    let Some(given) = patch.get(key) else {
        return Ok(());
    };
    match js_trim(given.as_str().ok_or(Stop::Unusable)?) {
        "" => _ = values.shift_remove(key),
        address => _ = values.insert(key.to_owned(), address.into()),
    }
    Ok(())
}

/// `setVoiceSettings(patch)`.
fn change(values: &mut Object, patch: &Object) -> Result<(), Stop> {
    let mut set = |key: &str, value: Value| {
        values.insert(key.to_owned(), value);
    };
    if let Some(engine) = patch.get("sttProvider").filter(|v| truthy(v)) {
        let engine = engine.as_str().filter(|e| listens(e));
        set("sttProvider", engine.unwrap_or("whisper").into());
    }
    if let Some(engine) = patch.get("ttsProvider").filter(|v| truthy(v)) {
        set("ttsProvider", engine.clone());
    }
    set_address(values, patch, "sttUrl")?;
    if let Some(voice) = patch.get("ttsVoice") {
        let voice = js_trim(voice.as_str().ok_or(Stop::Unusable)?);
        let engine = some_text(values, "ttsProvider").unwrap_or("elevenlabs");
        let engine = engine.to_owned();
        let mut voices = values
            .get("ttsVoices")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if voice.is_empty() {
            voices.shift_remove(&engine);
        } else {
            voices.insert(engine.clone(), voice.into());
        }
        if voices.is_empty() {
            values.shift_remove("ttsVoices");
        } else {
            values.insert("ttsVoices".to_owned(), voices.into());
        }
        if engine == "elevenlabs" {
            values.shift_remove("ttsVoice");
        }
    }
    if let Some(starred) = patch.get("ttsVoiceFavorites").filter(|v| truthy(v)) {
        let starred = starred.as_array().ok_or(Stop::Unusable)?;
        let starred: Vec<_> = starred.iter().take(FAVORITES).cloned().collect();
        values.insert("ttsVoiceFavorites".to_owned(), starred.into());
    }
    if touches_read_aloud(patch) {
        let ReadAloudFlags {
            tts_auto_speak,
            tts_conversation,
            tts_digest,
        } = apply_read_aloud_patch(effective_read_aloud(&flags(values)), &flags(patch));
        values.insert("ttsAutoSpeak".to_owned(), tts_auto_speak.into());
        values.insert("ttsConversation".to_owned(), tts_conversation.into());
        values.insert("ttsDigest".to_owned(), tts_digest.into());
    }
    if patch.get("ttsReadAloudChosen") == Some(&Value::Bool(true)) {
        values.insert("ttsReadAloudChosen".to_owned(), true.into());
    }
    set_address(values, patch, "dotsTtsUrl")
}

pub(super) fn settings(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    if asked.post() {
        let Ok(Value::Object(patch)) = serde_json::from_slice(asked.body) else {
            return Err(Stop::Unusable);
        };
        // On a copy first: a patch that cannot be used changes nothing.
        change(&mut group.values()?, &patch)?;
        group.update(|values| change(values, &patch))??;
    }
    Ok(done(view(group, &group.values()?)))
}

/// The folder in which another program on this machine leaves its endpoints.
fn mailbox(group: &SettingsGroup) -> PathBuf {
    group.home.join(".omp").join("voice_endpoints")
}

/// `importVoiceEndpoint(cfg)`.
fn keep(values: &mut Object, config: Value) {
    let mut all = list(values, "voiceEndpoints").to_vec();
    all.retain(|e| e.get("id") != config.get("id"));
    all.insert(0, config);
    all.truncate(ENDPOINTS);
    values.insert("voiceEndpoints".to_owned(), all.into());
}

/// When an endpoint was exported; 0 when it does not say.
fn exported(config: &Value) -> f64 {
    let at = config.get("exportedAt").filter(|at| !at.is_null());
    at.map_or(0.0, js_number)
}

/// `scanVoiceEndpointHandoff()`: what is new in the mailbox is imported; a file that cannot be used is named.
fn scan(group: &SettingsGroup) -> Result<(usize, Vec<Value>), Stop> {
    let mut files: Vec<_> = std::fs::read_dir(mailbox(group))
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.to_string_lossy().ends_with(".json"))
        .collect();
    files.sort();
    if files.is_empty() {
        return Ok((0, Vec::new()));
    }
    let values = group.values()?;
    let have = list(&values, "voiceEndpoints");
    let (mut new, mut rejects) = (Vec::new(), Vec::new());
    for path in files {
        let read = std::fs::read(&path).ok();
        // `readFileSync(.., "utf8")` drops no mark of byte order, which `JSON.parse` refuses.
        let json = read.and_then(|bytes| serde_json::from_slice(&bytes).ok());
        let parsed = json
            .ok_or_else(|| "unreadable or not JSON".to_owned())
            .and_then(|json: Value| voice_endpoint::parse(&json));
        match parsed {
            Err(why) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                rejects.push(json!({ "file": name, "reason": why }));
            }
            Ok(config) => {
                let known = have.iter().find(|e| e.get("id") == config.get("id"));
                if known.is_none_or(|k| exported(k) < exported(&config)) {
                    new.push(config);
                }
            }
        }
    }
    let imported = new.len();
    if imported > 0 {
        group.update(|values| new.into_iter().for_each(|config| keep(values, config)))?;
    }
    Ok((imported, rejects))
}

/// The endpoints with what else an answer says of them.
fn listed(group: &SettingsGroup) -> Result<Value, Stop> {
    let values = group.values()?;
    Ok(json!({
        "endpoints": list(&values, "voiceEndpoints"),
        "active": or(&values, "activeVoiceEndpointId", json!("")),
    }))
}

pub(super) fn endpoints(group: &SettingsGroup, _asked: &Asked<'_>) -> Routed {
    let (imported, rejects) = scan(group)?;
    let mut data = listed(group)?;
    data["handoffDir"] = json!(mailbox(group));
    data["imported"] = json!(imported);
    data["rejects"] = rejects.into();
    Ok(done(data))
}

pub(super) fn import(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let body = asked.members()?;
    let text = match body.get("json") {
        None | Some(Value::Null) => String::new(),
        Some(json) => lucid_session::util::js_string(json),
    };
    let Ok(json) = serde_json::from_str::<Value>(&text) else {
        return Ok(refused("That file is not JSON."));
    };
    let config = match voice_endpoint::parse(&json) {
        Ok(config) => config,
        Err(why) => return Ok(refused(&why)),
    };
    let id = config["id"].clone();
    group.update(|values| keep(values, config))?;
    let mut data = listed(group)?;
    data["imported"] = id;
    Ok(done(data))
}

/// The id `body` names, else an empty one.
fn id(body: &Object) -> &str {
    body.get("id").and_then(Value::as_str).unwrap_or_default()
}

pub(super) fn activate(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let body = asked.members()?;
    let id = id(&body);
    group.update(|values| {
        let all = list(values, "voiceEndpoints");
        let Some(chosen) = all.iter().find(|e| text(e, "id") == Some(id)).cloned() else {
            return;
        };
        let model = text(&chosen, "model").filter(|m| !m.is_empty());
        values.insert("activeVoiceEndpointId".to_owned(), chosen["id"].clone());
        values.insert("dotsTtsUrl".to_owned(), chosen["url"].clone());
        match model {
            Some(model) => _ = values.insert("dotsTtsModel".to_owned(), model.into()),
            None => _ = values.shift_remove("dotsTtsModel"),
        }
        values.insert("ttsProvider".to_owned(), "dots-tts".into());
    })?;
    let mut data = listed(group)?;
    data["url"] = view(group, &group.values()?)["dotsTtsUrl"].clone();
    Ok(done(data))
}

pub(super) fn remove(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let body = asked.members()?;
    let id = id(&body);
    group.update(|values| {
        let all = list(values, "voiceEndpoints").iter();
        let left: Vec<_> = all.filter(|e| text(e, "id") != Some(id)).cloned().collect();
        if left.is_empty() {
            values.shift_remove("voiceEndpoints");
        } else {
            values.insert("voiceEndpoints".to_owned(), left.into());
        }
        if values.get("activeVoiceEndpointId").and_then(Value::as_str) == Some(id) {
            values.shift_remove("activeVoiceEndpointId");
        }
    })?;
    Ok(done(listed(group)?))
}
