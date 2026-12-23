// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Declaring a Creator endpoint (`app.ts` `openCreatorEndpointPrompt`). A declaration is a URL or an
//! executable plus the NAME of a vault credential. The engine validates it and refuses a pasted
//! secret; this side only sends what was typed and repeats the engine's answer.

use serde_json::{Map, Value, json};

use super::prompt::{Field, Kind, Prompt};

const NOTE: &str = "LUCID stores a DECLARATION only: the endpoint or executable plus the NAME of a \
                    vault credential. The secret itself never lands in settings, and a pasted \
                    secret is refused.";

/// The dialog for `provider_id`.
pub(super) fn dialog(provider_id: &str) -> Prompt {
    let text = |name, label, value: &str, placeholder| {
        Field::new(name, label, Kind::Text, value, placeholder)
    };
    Prompt::new(
        format!("Connect {provider_id}"),
        NOTE.to_owned(),
        vec![
            text("id", "Id", &format!("{provider_id}-local"), "lowercase-id"),
            text("label", "Label", "", "what you call this box"),
            text(
                "baseUrl",
                "Base URL",
                "",
                "http://127.0.0.1:8188 (network providers)",
            ),
            text(
                "command",
                "Executable",
                "",
                "the app binary (Blender, Unreal, node for HyperFrames)",
            ),
            // An argument vector, one per line: never shell-split, so a path with spaces stays whole.
            Field::new(
                "args",
                "Arguments (one per line)",
                Kind::TextArea,
                "",
                "e.g. the hyperframes CLI entry script for node",
            ),
            text("vaultRef", "Vault credential name", "", "comfyui_token"),
            text("zone", "Zone", "local", "local, internal, external"),
            Field::new(
                "enclave",
                "Enclave (DGX, CUI-authorized host)",
                Kind::Check,
                "",
                "This endpoint runs on a DGX host inside the CUI enclave (the lockdown allows it).",
            ),
        ],
    )
}

/// The body of `POST /api/creator/endpoint`: only what was filled in.
pub(super) fn declaration(provider_id: &str, typed: &Prompt) -> Value {
    let mut endpoint = Map::new();
    endpoint.insert("providerId".into(), provider_id.into());
    endpoint.insert("enabled".into(), true.into());
    for name in ["id", "label", "baseUrl", "command", "vaultRef", "zone"] {
        let value = typed.value(name);
        if !value.is_empty() {
            endpoint.insert(name.into(), value.into());
        }
    }
    let args: Vec<&str> = typed
        .value("args")
        .lines()
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .collect();
    if !args.is_empty() {
        endpoint.insert("args".into(), json!(args));
    }
    if typed.value("enclave") == "1" {
        endpoint.insert("enclave".into(), true.into());
    }
    json!({ "endpoint": endpoint })
}
