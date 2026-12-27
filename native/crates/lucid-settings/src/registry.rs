// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The two lists of settings and what the owner does after a change. This is the one place that names them; a test
//! compares it with the tables of `docs/parity/settings-path.md`.

/// What the owner does after a change from outside is written, as its own routes do after the same change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Effect {
    /// Reads its environment from the settings again: keys and the `AskSage` settings.
    Env,
    /// Does [`Effect::Env`], sets the variables that come from the vault and writes `models.yml`.
    Credentials,
    /// Starts or stops the network watch of the Logs panel.
    Developer,
    /// Plans the automatic archive again.
    Archive,
    /// Off: switches automatic approval off in every lane. On: only for new lanes.
    Fleet,
    /// Starts or stops the compression proxy.
    Headroom,
    /// Locks the store that is no longer in use.
    Personal,
    /// Registers or removes the operating system's tasks for scheduled jobs.
    Wake,
    /// Restarts the main agent.
    Restart,
    /// Restarts the main agent in the new folder and tells the guests of a shared session.
    Workspace,
}

/// The order in which effects run.
const ORDER: [Effect; 10] = [
    Effect::Credentials,
    Effect::Env,
    Effect::Developer,
    Effect::Archive,
    Effect::Fleet,
    Effect::Headroom,
    Effect::Personal,
    Effect::Wake,
    Effect::Restart,
    Effect::Workspace,
];

use Effect::*;

/// Shown in the sender only once the owner has confirmed them. What is on neither list belongs here too.
pub const SECURITY: &[(&str, &[Effect])] = &[
    ("accounts", &[]),
    ("activeAccount", &[Restart]),
    ("activeVoiceEndpointId", &[]),
    ("asksageBaseUrl", &[Env, Restart]),
    ("asksageDatasets", &[Env, Restart]),
    ("asksageOnly", &[Restart]),
    ("asksagePersona", &[Env, Restart]),
    ("asksageQueryModel", &[Env, Restart]),
    ("attributionMode", &[]),
    ("checkerModel", &[]),
    ("chinaModelsAcknowledged", &[]),
    ("chosenModel", &[]),
    ("chosenModelSource", &[]),
    ("codeGraphAgent", &[Restart]),
    ("collabIceUrls", &[]),
    ("collabPreferDirectP2P", &[]),
    ("collabPublicRelayOptIn", &[]),
    ("collabRelayUrl", &[]),
    ("collabTurnCredentialRef", &[]),
    ("collabTurnUsername", &[]),
    ("creatorEndpoints", &[Credentials]),
    ("creatorTargets", &[Credentials]),
    ("developerMode", &[Developer, Restart]),
    ("dotsTtsModel", &[]),
    ("dotsTtsUrl", &[]),
    ("email", &[]),
    ("embeddings", &[Credentials]),
    ("fleetAutoApprove", &[Fleet]),
    ("fleetAutoRiskAcceptedAt", &[]),
    ("govconCui", &[]),
    ("headroomEnabled", &[Headroom]),
    ("jobsExternalWake", &[Wake]),
    ("judgmentProvider", &[Restart]),
    ("localProviders", &[Credentials]),
    ("mcpServers", &[Restart]),
    ("perCallModel", &[Restart]),
    ("personalAiExtract", &[]),
    ("personalScope", &[Personal]),
    ("personalizationEnabled", &[Personal]),
    ("rateLimitProbe", &[]),
    ("reportRepos", &[]),
    ("resultWindow", &[]),
    ("sandboxWindowsMode", &[Restart]),
    ("sessionArchive", &[Archive]),
    ("sessionModes", &[]),
    ("sttProvider", &[]),
    ("sttUrl", &[]),
    ("thirdPartyProvidersAcknowledged", &[]),
    ("ttsAutoSpeak", &[]),
    ("ttsConversation", &[]),
    ("ttsDigest", &[]),
    ("ttsProvider", &[]),
    ("vaultDestinations", &[]),
    ("voiceEndpoints", &[]),
    ("workspace", &[Workspace]),
];

/// What the owner does after a change to a setting on neither list.
pub const UNLISTED: &[Effect] = &[Credentials, Restart];

/// The sender shows its own change to one of these at once.
pub const ORDINARY: &[&str] = &[
    "asksageLimit",
    "judgeFailures",
    "lastModel",
    "modelsSeen",
    "oauthMemory",
    "recentWorkspaces",
    "theme",
    "tourSeen",
    "ttsReadAloudChosen",
    "ttsVoice",
    "ttsVoiceFavorites",
    "ttsVoices",
    "uiPrefs",
    "userRole",
    "username",
    "whatsNewSeen",
    "workspaceSetupAsked",
    "worldUpdatesAnnounced",
];

/// Maps: each entry is a setting of its own.
pub const MAPS: &[&str] = &[
    "accounts",
    "activeAccount",
    "judgeFailures",
    "sessionModes",
    "ttsVoices",
    "uiPrefs",
    "workspaceSetupAsked",
];

/// What the engine writes down for itself; nobody waits for these.
pub const NOTES: &[&str] = &["judgeFailures", "lastModel", "modelsSeen", "oauthMemory"];

/// Whether the setting is a security setting: on that list, or on neither.
pub fn is_security(key: &str) -> bool {
    !ORDINARY.contains(&key)
}

/// What the owner does after changes to these settings and `more`, in order, each at most once. `credentials` does what `env`
/// does, and `workspace` what `restart` does.
pub fn effects<'a>(keys: impl IntoIterator<Item = &'a str>, more: &[Effect]) -> Vec<Effect> {
    let mut wanted = more.to_vec();
    for key in keys {
        wanted.extend_from_slice(match SECURITY.iter().find(|(name, _)| *name == key) {
            Some((_, effects)) => effects,
            None if is_security(key) => UNLISTED,
            None => &[],
        });
    }
    ORDER
        .into_iter()
        .filter(|effect| match effect {
            Env => wanted.contains(&Env) && !wanted.contains(&Credentials),
            Restart => wanted.contains(&Restart) && !wanted.contains(&Workspace),
            _ => wanted.contains(effect),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_run_in_order_and_once() {
        assert_eq!(effects(["theme", "accounts"], &[]), []);
        assert_eq!(
            effects(["asksageOnly", "asksageBaseUrl", "activeAccount"], &[]),
            [Env, Restart]
        );
        assert_eq!(
            effects(["asksageBaseUrl", "embeddings"], &[]),
            [Credentials, Restart]
        );
        assert_eq!(
            effects(["workspace", "developerMode"], &[]),
            [Developer, Workspace]
        );
        assert_eq!(effects(["something new"], &[]), [Credentials, Restart]);
        assert_eq!(effects([], &[Credentials]), [Credentials]);
    }

    #[test]
    fn a_setting_on_neither_list_is_a_security_setting() {
        assert!(is_security("something new"));
        assert!(is_security("asksageOnly"));
        assert!(!is_security("theme"));
        for name in NOTES {
            assert!(!is_security(name), "{name}");
        }
        for (name, _) in SECURITY {
            assert!(!ORDINARY.contains(name), "{name} is on both lists");
        }
    }
}
