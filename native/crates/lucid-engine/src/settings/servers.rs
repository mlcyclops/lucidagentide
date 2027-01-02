// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `/api/mcp*` and `/api/agents*`: the tool servers and the remote agents that the agent program gets at its start, so
//! every change restarts it. A token is never shown, only whether there is one and how it ends.

use lucid_features::remote_agents::{AGENTS_FILE_ENV, AgentInput, RemoteAgents};
use lucid_session::util::{js_string, js_trim, len_utf16, truthy};
use lucid_settings::change::Object;
use serde_json::{Value, json};

use super::{Answer, Asked, Routed, SettingsGroup, Stop, done, json_answer, list, on, or, text};
use crate::proof::random_hex;

const SERVERS: &str = "mcpServers";

/// `String(body[key] ?? "")`.
fn word(body: &Object, key: &str) -> String {
    given(body, key).unwrap_or_default()
}

/// `String(body[key])` when it is there.
fn given(body: &Object, key: &str) -> Option<String> {
    body.get(key).filter(|v| !v.is_null()).map(js_string)
}

/// `{"ok":true}`.
fn ok() -> Answer {
    json_answer(&json!({ "ok": true }))
}

/// `text.slice(-4)`.
fn last_four(token: &str) -> String {
    let units: Vec<u16> = token.encode_utf16().collect();
    let from = len_utf16(token).saturating_sub(4);
    String::from_utf16_lossy(units.get(from..).unwrap_or_default())
}

/// A tool server as it is shown.
fn server(entry: &Value) -> Value {
    let mut out = json!({});
    for key in ["id", "name", "transport", "url", "enabled"] {
        if let Some(value) = entry.get(key) {
            out[key] = value.clone();
        }
    }
    out["hasToken"] = text(entry, "token").is_some_and(|t| !t.is_empty()).into();
    out
}

pub(super) fn mcp(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    if !asked.post() {
        let values = group.values()?;
        let all: Vec<_> = list(&values, SERVERS)
            .iter()
            .map(|entry| {
                let mut out = server(entry);
                if let Some(token) = text(entry, "token").filter(|t| !t.is_empty()) {
                    out["tokenLast4"] = last_four(token).into();
                }
                out
            })
            .collect();
        return Ok(done(all.into()));
    }
    let body = asked.members()?;
    let id = match body.get("id").filter(|id| truthy(id)) {
        Some(id) => id.clone(),
        None => format!("mcp-{}", random_hex::<4>().map_err(Stop::File)?).into(),
    };
    let name = word(&body, "name");
    let name = Some(js_trim(&name)).filter(|n| !n.is_empty());
    let sse = body.get("transport").and_then(Value::as_str) == Some("sse");
    let mut entry = json!({
        "id": id,
        "name": name.unwrap_or("MCP server"),
        "transport": if sse { "sse" } else { "http" },
        "url": js_trim(&word(&body, "url")),
    });
    let token = given(&body, "token").unwrap_or_default();
    let token = js_trim(&token);
    if !token.is_empty() {
        entry["token"] = token.into();
    }
    entry["enabled"] = or(&body, "enabled", json!(true));
    if token.is_empty() {
        // What the vault holds under its name is not its token.
        entry["tokenRef"] = json!("");
    }
    let shown = server(&entry);
    group.update(|values| {
        let mut all = list(values, SERVERS).to_vec();
        match all.iter_mut().find(|e| e.get("id") == entry.get("id")) {
            Some(old) => *old = entry,
            None => all.push(entry),
        }
        values.insert(SERVERS.to_owned(), all.into());
    })?;
    group.agent.restart();
    Ok(done(shown))
}

pub(super) fn mcp_remove(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let id = word(&asked.members()?, "id");
    group.update(|values| {
        let mut all = list(values, SERVERS).to_vec();
        all.retain(|e| text(e, "id") != Some(&id));
        values.insert(SERVERS.to_owned(), all.into());
    })?;
    group.agent.restart();
    Ok(ok())
}

pub(super) fn mcp_toggle(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let body = asked.members()?;
    let (id, enabled) = (word(&body, "id"), on(&body, "enabled"));
    group.update(|values| {
        let all = values.get_mut(SERVERS).and_then(Value::as_array_mut);
        let mut all = all.into_iter().flatten();
        if let Some(entry) = all.find(|e| text(e, "id") == Some(&id)) {
            entry["enabled"] = enabled.into();
        }
    })?;
    group.agent.restart();
    Ok(ok())
}

fn agents_file(group: &SettingsGroup) -> RemoteAgents {
    RemoteAgents::new(group.env(AGENTS_FILE_ENV), &group.home)
}

/// A remote agent as it is shown.
fn agent(entry: &Value) -> Value {
    let mut out = json!({});
    for key in ["id", "name", "kind", "command", "args", "remoteUrl"] {
        if let Some(value) = entry.get(key) {
            out[key] = value.clone();
        }
    }
    let policy = entry.get("permissionPolicy").filter(|p| !p.is_null());
    out["permissionPolicy"] = policy.cloned().unwrap_or(json!("deny"));
    if let Some(enabled) = entry.get("enabled") {
        out["enabled"] = enabled.clone();
    }
    out
}

pub(super) fn agents(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let file = agents_file(group);
    if !asked.post() {
        return Ok(done(file.list().iter().map(agent).collect()));
    }
    let body = asked.members()?;
    let is = |key: &str, word: &str| body.get(key).and_then(Value::as_str) == Some(word);
    let kind = ["hermes", "openclaw"].into_iter().find(|k| is("kind", k));
    let args = match body.get("args") {
        Some(Value::Array(args)) => args.iter().map(js_string).collect(),
        Some(Value::String(args)) => args
            .split(|c: char| js_trim(c.encode_utf8(&mut [0; 4])).is_empty())
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    };
    // The file has no lock of its own.
    let turn = group.in_turn();
    let entry = file
        .upsert(&AgentInput {
            id: body.get("id").and_then(Value::as_str).map(str::to_owned),
            name: word(&body, "name"),
            kind: kind.map(str::to_owned),
            command: word(&body, "command"),
            args,
            cwd: given(&body, "cwd"),
            remote_url: given(&body, "remoteUrl"),
            allow: is("permissionPolicy", "allow"),
            enabled: body.get("enabled").and_then(Value::as_bool),
            ..AgentInput::default()
        })
        .map_err(Stop::File)?;
    drop(turn);
    group.agent.restart();
    Ok(done(agent(&entry)))
}

pub(super) fn agents_remove(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let id = word(&asked.members()?, "id");
    let turn = group.in_turn();
    agents_file(group).remove(&id).map_err(Stop::File)?;
    drop(turn);
    group.agent.restart();
    Ok(ok())
}

pub(super) fn agents_toggle(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let body = asked.members()?;
    let turn = group.in_turn();
    let changed = agents_file(group).set_enabled(&word(&body, "id"), on(&body, "enabled"));
    drop(turn);
    changed.map_err(Stop::File)?;
    group.agent.restart();
    Ok(ok())
}
