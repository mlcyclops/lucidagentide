// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which models the New agent form and the lane cards may offer: the CUI lockdown and
//! unavailable filters of `modelOptions` (`desktop/renderer/app.ts`), over the predicate in
//! `desktop/lockdown_route.ts`. Pure; `policy` reads the settings.
//!
//! This mirrors the model picker's filter: `providers::picker::curated_models` with
//! `providers::picker_families::{is_lockdown_routable, enclave_provider_set, is_api_only_model}`.
//! Names and signatures match, so those functions replace these once both are on one branch.

use std::collections::HashSet;

/// The one id `UNAVAILABLE` lists: restricted until the government clears it.
const UNAVAILABLE: &str = "claude-mythos-5";

/// Whether the org-managed `asksageOnly` lock is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ManagedLock {
    /// No org-managed lock.
    Off,
    /// The org-managed lock is on: enclave attestations do not widen it.
    On,
}

/// The slice of a local provider definition the filter reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalProviderRef {
    /// The omp provider slug.
    pub(crate) omp_provider: String,
    /// Enabled in Settings.
    pub(crate) enabled: bool,
    /// Attested as a DGX enclave host.
    pub(crate) enclave: bool,
}

/// The known settings that decide whether a model may be offered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Rules {
    /// Under CUI lockdown, the enclave provider set ([`enclave_provider_set`]); `None` when off.
    pub(crate) lockdown: Option<HashSet<String>>,
    /// A Claude sign-in or API key is connected (`claudeAuthed`).
    pub(crate) claude_ok: bool,
}

impl Rules {
    /// The filter of `modelOptions`: `value` is available, and lockdown is off or allows its route.
    pub(crate) fn allows(&self, value: &str) -> bool {
        !self.unavailable(value)
            && self
                .lockdown
                .as_ref()
                .is_none_or(|enclave| is_lockdown_routable(value, enclave))
    }

    /// `unavailableReason`: true when it gives a reason.
    fn unavailable(&self, value: &str) -> bool {
        if is_api_only_model(value) && !is_gov_model(value) {
            return !self.claude_ok;
        }
        short_model_id(value) == UNAVAILABLE
    }
}

/// `shortModelId`: the id without an `anthropic/` or `asksage-<name>/` prefix.
fn short_model_id(value: &str) -> &str {
    let v = value.strip_prefix("anthropic/").unwrap_or(value);
    match v.strip_prefix("asksage-").and_then(|r| r.split_once('/')) {
        Some((name, id)) if !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase()) => id,
        _ => v,
    }
}

/// A gov-gateway (`AskSage`) model.
fn is_gov_model(value: &str) -> bool {
    value.to_ascii_lowercase().contains("asksage")
}

/// A pay-as-you-go API-only Claude model (Fable, Mythos).
fn is_api_only_model(value: &str) -> bool {
    let bare = value
        .split_once('/')
        .map_or(value, |(_, id)| id)
        .to_ascii_lowercase();
    ["claude-fable", "claude-mythos"].into_iter().any(|head| {
        bare.match_indices(head)
            .any(|(i, _)| !bare[i + head.len()..].starts_with(|c: char| c.is_ascii_lowercase()))
    })
}

/// A model reported under an `asksage`-prefixed provider (or a bare `asksage...` id).
fn is_asksage_routed(value: &str) -> bool {
    let head = value.split_once('/').map_or(value, |(p, _)| p);
    head.to_ascii_lowercase().starts_with("asksage")
}

/// The lowercased omp keys of enabled, enclave-attested local providers; empty under a managed
/// lock.
pub(crate) fn enclave_provider_set(
    providers: &[LocalProviderRef],
    managed: ManagedLock,
) -> HashSet<String> {
    if managed == ManagedLock::On {
        return HashSet::new();
    }
    providers
        .iter()
        .filter(|p| p.enabled && p.enclave && !p.omp_provider.is_empty())
        .map(|p| p.omp_provider.to_ascii_lowercase())
        .collect()
}

/// The lockdown model predicate: `AskSage`-routed, or served by an enclave provider.
fn is_lockdown_routable(value: &str, enclave: &HashSet<String>) -> bool {
    if is_asksage_routed(value) {
        return true;
    }
    value
        .split_once('/')
        .is_some_and(|(p, _)| !p.is_empty() && enclave.contains(&p.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dgx(enabled: &str, enclave: &str) -> LocalProviderRef {
        LocalProviderRef {
            omp_provider: "DGX".into(),
            enabled: enabled == "enabled",
            enclave: enclave == "enclave",
        }
    }

    fn locked(providers: &[LocalProviderRef], managed: ManagedLock) -> Rules {
        Rules {
            lockdown: Some(enclave_provider_set(providers, managed)),
            claude_ok: true,
        }
    }

    #[test]
    fn allowed_lockdown_off_keeps_direct_models() {
        let r = Rules::default();
        assert!(r.allows("anthropic/claude-opus-5-5"));
        assert!(r.allows("asksage-openai/gpt-6"));
    }

    #[test]
    fn allowed_lockdown_on_keeps_only_allowed_routes() {
        let r = locked(&[dgx("enabled", "enclave")], ManagedLock::Off);
        assert!(r.allows("asksage-openai/gpt-6"));
        assert!(r.allows("dgx/llama"));
        assert!(!r.allows("anthropic/claude-opus-5-5"));
        // "asksage" counts in the provider only, and a bare or empty id has no allowed route.
        assert!(!r.allows("openai/asksage-clone"));
        assert!(!r.allows("dgx"));
        assert!(!r.allows(""));
    }

    #[test]
    fn allowed_enclave_needs_both_flags_and_no_managed_lock() {
        for p in [dgx("off", "enclave"), dgx("enabled", "plain")] {
            assert!(!locked(&[p], ManagedLock::Off).allows("dgx/llama"));
        }
        let managed = locked(&[dgx("enabled", "enclave")], ManagedLock::On);
        assert!(!managed.allows("dgx/llama"));
        assert!(managed.allows("asksage-openai/gpt-6"));
    }

    #[test]
    fn allowed_drops_unavailable_models() {
        let signed_out = Rules::default();
        let signed_in = Rules {
            claude_ok: true,
            ..Rules::default()
        };
        for m in ["anthropic/claude-fable-5", "anthropic/claude-mythos-5"] {
            assert!(!signed_out.allows(m), "{m} needs a Claude account");
            assert!(signed_in.allows(m), "{m}");
        }
        // The gateway's copy needs no Claude account, but the restricted id stays out.
        assert!(signed_out.allows("asksage-anthropic/claude-fable-5"));
        assert!(!signed_in.allows("asksage-anthropic/claude-mythos-5"));
        assert!(signed_out.allows("other/claude-fables"));
    }
}
