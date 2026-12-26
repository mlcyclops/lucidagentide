// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/ask_lucid_features.ts` (P-ASKLUCID.6, ADR-0587): what LUCID can do, and which of it
//! this user has not touched. When suggestions from the work run dry, Lucid brings up one feature the
//! user has not used and offers to open it or set it up, as a proposal the user confirms.
//!
//! "Not used" is decided from things the app already knows: whether a lane, a goal or a knowledge graph
//! exists, whether a setting is on, and a ledger of which panel kinds have ever been open (never their
//! content). The catalog is short on purpose and every entry is something this build has.

use lucid_base::json;
use serde_json::Value;

use crate::ask_lucid_actions::{AskSettingKey, AskView};

/// How Lucid offers a feature: always something the user can confirm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FeatureOffer {
    /// Propose opening this view.
    View(AskView),
    /// Propose changing this setting to this value.
    Setting(AskSettingKey, &'static str),
}

/// One catalog entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AskFeature {
    /// Its id in the ledger.
    pub id: &'static str,
    /// Its name.
    pub title: &'static str,
    /// What it does for the user.
    pub pitch: &'static str,
    /// Panel kinds whose being open proves the feature was found.
    pub surfaces: &'static [&'static str],
    /// How Lucid offers it.
    pub offer: FeatureOffer,
}

/// The catalog, in the order suggestions are made.
pub const ASK_FEATURES: [AskFeature; 9] = [
    AskFeature {
        id: "fleet",
        title: "Fleet agents",
        pitch: "Run several agents side by side, each with its own task, and watch them all from one grid.",
        surfaces: &["Fleet grid", "Fleet Orbit map"],
        offer: FeatureOffer::View(AskView::Fleet),
    },
    AskFeature {
        id: "knowledge",
        title: "The knowledge graph",
        pitch: "Import chat history or notes so the agent and Lucid can draw on what you already know. It is private and encrypted.",
        surfaces: &["Knowledge graph"],
        offer: FeatureOffer::View(AskView::Knowledge),
    },
    AskFeature {
        id: "preview",
        title: "The Preview panel",
        pitch: "See an HTML page beside the chat. The agent can inspect it and take a screenshot of it, so it can check its own work.",
        surfaces: &["Preview panel"],
        offer: FeatureOffer::View(AskView::Preview),
    },
    AskFeature {
        id: "orbit-goal",
        title: "A Fleet Orbit goal",
        pitch: "Give the fleet one standing goal with tasks and success criteria. Agents pick up the tasks and you tick off the criteria.",
        surfaces: &[],
        offer: FeatureOffer::View(AskView::Orbit),
    },
    AskFeature {
        id: "skills",
        title: "Skills",
        pitch: "Reusable instructions the agent loads for a kind of task, so you do not repeat yourself.",
        surfaces: &["Skills"],
        offer: FeatureOffer::View(AskView::Skills),
    },
    AskFeature {
        id: "local-models",
        title: "Local models",
        pitch: "Connect a self-hosted model such as Ollama, llama.cpp or vLLM. LUCID sizes tool output to its context window.",
        surfaces: &[],
        offer: FeatureOffer::View(AskView::LocalModels),
    },
    AskFeature {
        id: "voice",
        title: "Voice input",
        pitch: "Talk instead of typing: Ctrl or Cmd+D toggles the microphone, and Ctrl or Cmd+G starts a hands-free conversation.",
        surfaces: &[],
        offer: FeatureOffer::View(AskView::Voice),
    },
    AskFeature {
        id: "holiday-theme",
        title: "Holiday themes",
        pitch: "LUCID can follow the calendar and dress for the season by itself.",
        surfaces: &[],
        offer: FeatureOffer::Setting(AskSettingKey::SeasonFollow, "on"),
    },
    AskFeature {
        id: "auto-archive",
        title: "Auto-archive old sessions",
        pitch: "Sessions you have not touched for a while move to an Archived group, so the list stays short. Nothing is deleted.",
        surfaces: &[],
        offer: FeatureOffer::Setting(AskSettingKey::SessionsAutoArchive, "on"),
    },
];

/// The renderer's storage key of the ledger.
pub const FEATURES_SEEN_KEY: &str = "lucid.features.seen.v1";

fn is_catalog_id(id: &str) -> bool {
    ASK_FEATURES.iter().any(|f| f.id == id)
}

/// The ledger of feature ids the user has found, from storage. Unknown ids are dropped.
pub fn parse_seen(text: Option<&str>) -> Vec<String> {
    let raw = text.and_then(|t| json::parse(t).ok()).unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    for v in raw
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if is_catalog_id(v) && !out.iter().any(|o| o == v) {
            out.push(v.to_owned());
        }
    }
    out
}

/// The features proven found by these open panel kinds.
pub fn features_from_surfaces(kinds: &[String]) -> Vec<&'static str> {
    ASK_FEATURES
        .iter()
        .filter(|f| f.surfaces.iter().any(|s| kinds.iter().any(|k| k == s)))
        .map(|f| f.id)
        .collect()
}

/// The ledger with `ids` added, and whether anything changed.
pub fn add_seen(seen: &[String], ids: &[String]) -> (Vec<String>, bool) {
    let mut next = seen.to_vec();
    for id in ids {
        if is_catalog_id(id) && !next.contains(id) {
            next.push(id.clone());
        }
    }
    let changed = next.len() != seen.len();
    (next, changed)
}

/// What the app knows about what this user has used.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts, one per TS `FeatureSignals` field"
)]
pub struct FeatureSignals {
    /// The ledger.
    pub seen: Vec<String>,
    /// How many agents exist.
    pub lanes: usize,
    /// A Fleet Orbit goal exists.
    pub orbit_goal: bool,
    /// A knowledge graph exists.
    pub knowledge: bool,
    /// The calendar is followed, or a special theme is on.
    pub season_on: bool,
    /// Old sessions are archived by themselves.
    pub auto_archive: bool,
    /// A local model provider is connected.
    pub local_models: bool,
}

/// The features this user has not used, in catalog order.
pub fn unused_features(sig: &FeatureSignals) -> Vec<&'static AskFeature> {
    let used = |id: &str| {
        sig.seen.iter().any(|s| s == id)
            || match id {
                "fleet" => sig.lanes > 0 || sig.orbit_goal,
                "orbit-goal" => sig.orbit_goal,
                "knowledge" => sig.knowledge,
                "holiday-theme" => sig.season_on,
                "auto-archive" => sig.auto_archive,
                "local-models" => sig.local_models,
                _ => false,
            }
    };
    ASK_FEATURES.iter().filter(|f| !used(f.id)).collect()
}

/// What a feature suggestion asks when its chip is pressed.
pub fn feature_question(f: &AskFeature) -> String {
    format!(
        "Tell me about {}: what it would do for what I am working on. If it makes sense, propose opening it or setting it up.",
        f.title
    )
}

/// Added to the brief.
pub const ASK_FEATURES_BRIEF: &str = concat!(
    "LUCID has features this user may never have found. You are shown the ones they have not used yet.\n",
    "When nothing in the snapshot points to a useful next step, when the user asks what else LUCID can do, or when they seem unsure what to ask, bring up ONE of those features: say in one or two sentences what it would do for them given what they are working on, then offer to open it or set it up as a proposal.\n",
    "Mention a feature only from that list, and never more than one in a reply unless the user asked for a list.",
);

/// The unused features as text for Lucid. `Debug` is safe: every word is from the catalog.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnusedFeaturesContext {
    /// The text, empty when no id was from the catalog.
    pub text: String,
    /// How many features it lists.
    pub features: usize,
}

/// The unused features from ids the renderer posted. Only catalog ids count, and every word shown comes
/// from the catalog, never from the post.
pub fn unused_features_context(ids: &Value) -> UnusedFeaturesContext {
    let wanted = |id: &str| {
        ids.as_array()
            .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(id)))
    };
    let rows: Vec<String> = ASK_FEATURES
        .iter()
        .filter(|f| wanted(f.id))
        .map(|f| {
            let how = match f.offer {
                FeatureOffer::View(view) => format!("open_view \"{}\"", view.as_str()),
                FeatureOffer::Setting(key, value) => {
                    format!("set_setting {} = {value}", key.as_str())
                }
            };
            format!("- {}: {} (to offer it: {how})", f.title, f.pitch)
        })
        .collect();
    if rows.is_empty() {
        return UnusedFeaturesContext::default();
    }
    UnusedFeaturesContext {
        text: format!("Features this user has not used yet:\n{}", rows.join("\n")),
        features: rows.len(),
    }
}
