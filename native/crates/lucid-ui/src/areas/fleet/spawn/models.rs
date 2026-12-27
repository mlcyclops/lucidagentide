// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The new-agent form's model list (`desktop/renderer/spoke_prefs.ts`): `spawnModelDefault`
//! and `fleetModelOptions`.

use super::super::allowed::Rules;

/// One offered model: `value` is the id, `label` the catalog's display name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModelOption {
    /// The model id (`provider/model`).
    pub(crate) value: String,
    /// The display name, "" when the catalog gave none.
    pub(crate) label: String,
}

/// `providerRoute`: the id's provider prefix, or "".
fn provider_route(value: &str) -> &str {
    value.trim().split_once('/').map_or("", |(r, _)| r)
}

/// `bareModelId`: the id without its provider, lowercased.
fn bare_model_id(value: &str) -> String {
    let v = value.trim();
    v.rsplit_once('/').map_or(v, |(_, m)| m).to_lowercase()
}

/// `spawnModelDefault`: the remembered spoke model when still offered, else the master's, else
/// the first offered, else "" (the engine's default). A remembered auth twin of the master's
/// model loses to the master's route.
pub(crate) fn spawn_model_default(
    options: &[ModelOption],
    remembered: &str,
    master: &str,
) -> String {
    let r = remembered.trim();
    let m = master.trim();
    let bare = bare_model_id(m);
    if !m.is_empty() && !r.is_empty() && r != m && !bare.is_empty() && bare_model_id(r) == bare {
        return m.to_owned();
    }
    if !r.is_empty() && options.iter().any(|o| o.value == r) {
        return r.to_owned();
    }
    if !m.is_empty() {
        return m.to_owned();
    }
    options.first().map(|o| o.value.clone()).unwrap_or_default()
}

/// The model the form starts on: [`spawn_model_default`] over the `offered` (already filtered)
/// models, where the master's model counts only when `rules` allow it. `Some("")` is the engine's
/// default. `None` means nothing may be sent: no model is allowed, and an agent started without
/// one runs the master's.
pub(crate) fn start_model(
    rules: &Rules,
    offered: &[ModelOption],
    remembered: &str,
    master: &str,
) -> Option<String> {
    let main = if rules.allows(master) { master } else { "" };
    let pick = spawn_model_default(offered, remembered, main);
    let default_ok = master.is_empty() && rules.lockdown.is_none();
    (!pick.is_empty() || default_ok).then_some(pick)
}

/// `loginLabel`.
fn login_label(route: &str) -> &'static str {
    match route {
        "xai-oauth" => "X sign-in",
        "xai" => "API key",
        "anthropic" => "Anthropic",
        "openai-codex" => "Codex",
        "openai" => "OpenAI API key",
        "github-copilot" => "Copilot",
        "google-gemini-cli" => "Gemini sign-in",
        "google-antigravity" => "Antigravity",
        _ => "",
    }
}

/// `fleetModelOptions`: a display name shared by two logins leads with the login.
pub(crate) fn fleet_model_options(options: &[ModelOption]) -> Vec<ModelOption> {
    let name_of = |o: &ModelOption| {
        let n = if o.label.is_empty() {
            o.value.trim()
        } else {
            o.label.trim()
        };
        if n.is_empty() {
            o.value.clone()
        } else {
            n.to_owned()
        }
    };
    let names: Vec<String> = options.iter().map(name_of).collect();
    options
        .iter()
        .zip(&names)
        .map(|(o, name)| {
            let route = provider_route(&o.value);
            let shared = names.iter().filter(|n| *n == name).count() > 1;
            let label = if shared && !route.is_empty() {
                let login = login_label(route);
                let login = if login.is_empty() {
                    route.replace('-', " ")
                } else {
                    login.to_owned()
                };
                format!("{login}: {name}")
            } else {
                name.clone()
            };
            ModelOption {
                value: o.value.clone(),
                label,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn opt(v: &str, l: &str) -> ModelOption {
        ModelOption {
            value: v.into(),
            label: l.into(),
        }
    }

    fn golden_opts() -> Vec<ModelOption> {
        vec![
            opt("xai/grok-4.7", "Grok 4.7"),
            opt("xai-oauth/grok-4.7", "Grok 4.7"),
            opt("anthropic/opus", "Opus"),
            opt("plain", ""),
            opt("my-route/x", "Dup"),
            opt("other-route/y", "Dup"),
            opt("z", "  "),
        ]
    }

    #[test]
    fn spawn_model_default_cases() {
        let o = [
            opt("anthropic/claude-opus-5-5", ""),
            opt("anthropic/claude-sonnet-5", ""),
            opt("openai/gpt-6", ""),
        ];
        assert_eq!(
            spawn_model_default(&o, "anthropic/claude-sonnet-5", "anthropic/claude-opus-5-5"),
            "anthropic/claude-sonnet-5"
        );
        assert_eq!(
            spawn_model_default(&o, "retired/model", "openai/gpt-6"),
            "openai/gpt-6"
        );
        assert_eq!(spawn_model_default(&o, "", ""), "anthropic/claude-opus-5-5");
        assert_eq!(spawn_model_default(&[], "", ""), "");
        let g = [
            opt("xai/grok-4.7", "Grok 4.7"),
            opt("xai-oauth/grok-4.7", "Grok 4.7"),
        ];
        assert_eq!(
            spawn_model_default(&g, "xai/grok-4.7", "xai-oauth/grok-4.7"),
            "xai-oauth/grok-4.7"
        );
        assert_eq!(
            spawn_model_default(&g, "xai-oauth/grok-4.7", "xai-oauth/grok-4.7"),
            "xai-oauth/grok-4.7"
        );
    }

    fn locked() -> Rules {
        Rules {
            lockdown: Some(std::collections::HashSet::new()),
            claude_ok: true,
        }
    }

    #[test]
    fn start_model_skips_a_master_that_is_not_allowed() {
        let gov = [opt("asksage-openai/gpt-6", "GPT 6")];
        assert_eq!(
            start_model(&locked(), &gov, "", "anthropic/claude-opus-5-5").as_deref(),
            Some("asksage-openai/gpt-6")
        );
        assert_eq!(
            start_model(&locked(), &gov, "", "asksage-openai/gpt-6-sol").as_deref(),
            Some("asksage-openai/gpt-6-sol"),
            "an allowed master wins"
        );
    }

    #[test]
    fn start_model_skips_a_remembered_model_that_is_not_allowed() {
        let gov = [
            opt("asksage-openai/gpt-6", "GPT 6"),
            opt("asksage-google/gemini-4", "Gemini 4"),
        ];
        let start = |remembered: &str| {
            start_model(&locked(), &gov, remembered, "anthropic/claude-opus-5-5")
        };
        assert_eq!(
            start("anthropic/claude-sonnet-5").as_deref(),
            Some("asksage-openai/gpt-6")
        );
        assert_eq!(
            start("asksage-google/gemini-4").as_deref(),
            Some("asksage-google/gemini-4"),
            "an allowed one is kept"
        );
    }

    #[test]
    fn start_model_never_falls_back_to_an_engine_default_that_is_not_allowed() {
        let main = "anthropic/claude-opus-5-5";
        assert_eq!(start_model(&locked(), &[], "", main), None);
        assert_eq!(start_model(&locked(), &[], "", ""), None);
        let off = Rules::default();
        assert_eq!(start_model(&off, &[], "", main).as_deref(), Some(main));
        assert_eq!(start_model(&off, &[], "", "").as_deref(), Some(""));
        assert_eq!(
            start_model(&off, &[], "", "anthropic/claude-fable-5"),
            None,
            "an unavailable master"
        );
    }

    #[test]
    fn matches_the_ts_golden() {
        let g: Value = serde_json::from_str(include_str!(
            "../../../../../../fixtures/lucid-ui/fleet/spawn/models_golden.json"
        ))
        .expect("golden");
        let opts = golden_opts();
        let got: Vec<(String, String)> = fleet_model_options(&opts)
            .into_iter()
            .map(|o| (o.value, o.label))
            .collect();
        let want: Vec<(String, String)> =
            serde_json::from_value(g["labels"].clone()).expect("labels");
        assert_eq!(got, want);
        let cases: Vec<(String, String, String)> =
            serde_json::from_value(g["defaults"].clone()).expect("defaults");
        for (r, m, want) in cases {
            assert_eq!(spawn_model_default(&opts, &r, &m), want, "{r:?} {m:?}");
        }
        assert_eq!(g["empty"], "");
    }
}
