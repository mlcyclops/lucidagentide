// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `/api/chat-bg`: the picture behind the chat, in a file of its own.

use lucid_session::chat_bg::{ChatBg, ChatBgPatch, load_chat_bg_in, save_chat_bg_in};
use serde_json::{Value, json};

use super::{Asked, Routed, SettingsGroup, done, json_answer};

fn view(background: &ChatBg) -> Value {
    json!({
        "image": background.image,
        "mode": background.mode.as_str(),
        "opacity": background.opacity,
    })
}

pub(super) fn chat_background(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let folder = group.home.join(".omp");
    if !asked.post() {
        return Ok(done(view(&load_chat_bg_in(&folder))));
    }
    let body = asked.members()?;
    let word = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let saved = save_chat_bg_in(
        &folder,
        &ChatBgPatch {
            image: body.get("image").and_then(Value::as_str).map(str::to_owned),
            // One that is there and of another type is none, not the stored one.
            mode: body.get("mode").map(word),
            opacity: body.get("opacity").map(|o| o.as_f64().unwrap_or(f64::NAN)),
        },
    );
    let mut answer = json!({ "ok": saved.ok, "data": saved.data.as_ref().map(view) });
    if let Some(error) = saved.error {
        answer["error"] = error.into();
    }
    Ok(json_answer(&answer))
}
