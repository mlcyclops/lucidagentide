// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Provider Hub's grouping and data-sovereignty gate, a pure port of
//! `desktop/renderer/provider_hub.ts`, plus the tile badge text of `app.ts` `hubTileHtml`.
//!
//! The open-weight / non-U.S. section is locked until the user types ACKNOWLEDGE, and while it is
//! locked none of its providers are emitted, so nothing about them renders before opt-in.

use std::collections::HashSet;

use super::auth::{AuthStatus, ProviderAuth};

/// Providers on the `others` auth plumbing that are not chat-model providers (voice, judgment).
pub const HUB_NON_MODEL_EXCLUDE: [&str; 2] = ["elevenlabs", "typesafe"];

/// Which hub section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum HubSectionKey {
    /// Government gateway.
    Gateway,
    /// Frontier (U.S.) providers.
    Frontier,
    /// Open-weight and regional providers, behind the acknowledgment.
    Open,
}

impl HubSectionKey {
    /// The TypeScript name: `gateway`, `frontier`, `open`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Gateway => "gateway",
            Self::Frontier => "frontier",
            Self::Open => "open",
        }
    }
}

/// One provider tile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubProvider {
    /// Provider id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Has a usable credential.
    pub configured: bool,
    /// Offers an OAuth Connect.
    pub can_oauth: bool,
    /// Sign-in only: OAuth with no key field.
    pub oauth_only: bool,
}

/// One hub section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubSection {
    /// Which section.
    pub key: HubSectionKey,
    /// Heading.
    pub title: &'static str,
    /// Small text beside the heading.
    pub subtitle: &'static str,
    /// Behind the acknowledgment; `providers` is empty then.
    pub locked: bool,
    /// Its tiles.
    pub providers: Vec<HubProvider>,
}

/// Options of [`build_hub_sections`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HubOpts {
    /// The user typed ACKNOWLEDGE to unlock third-party / non-U.S. providers.
    pub third_party_ack: bool,
}

fn excluded(p: &ProviderAuth) -> bool {
    HUB_NON_MODEL_EXCLUDE.contains(&p.id.as_str())
}

/// Configured: an active OAuth login, a saved primary key, or any extra field set.
pub fn provider_configured(p: &ProviderAuth) -> bool {
    p.oauth_active || p.key_set || p.fields.iter().any(|f| f.set)
}

fn to_hub(p: &ProviderAuth) -> HubProvider {
    HubProvider {
        id: p.id.clone(),
        name: p.name.clone(),
        configured: provider_configured(p),
        can_oauth: p.can_oauth,
        oauth_only: p.can_oauth && p.env.is_empty(),
    }
}

/// The hub's sections: gateway (if any), frontier (if any), then the open section, which is always
/// kept so its gate can render.
pub fn build_hub_sections(auth: Option<&AuthStatus>, opts: HubOpts) -> Vec<HubSection> {
    let empty = AuthStatus::default();
    let auth = auth.unwrap_or(&empty);
    let mut sections = Vec::with_capacity(3);
    if !auth.gateway.is_empty() {
        sections.push(HubSection {
            key: HubSectionKey::Gateway,
            title: "Government gateway",
            subtitle: "accredited gov proxy \u{b7} AskSage",
            locked: false,
            providers: auth.gateway.iter().map(to_hub).collect(),
        });
    }
    if !auth.majors.is_empty() {
        sections.push(HubSection {
            key: HubSectionKey::Frontier,
            title: "Frontier providers",
            subtitle: "U.S. labs \u{b7} sign in or paste a key",
            locked: false,
            providers: auth.majors.iter().map(to_hub).collect(),
        });
    }
    sections.push(HubSection {
        key: HubSectionKey::Open,
        title: "Open-weight & regional",
        subtitle: "third-party \u{b7} non-U.S. / custom",
        locked: !opts.third_party_ack,
        providers: if opts.third_party_ack {
            auth.others
                .iter()
                .filter(|p| !excluded(p))
                .map(to_hub)
                .collect()
        } else {
            Vec::new()
        },
    });
    sections
}

/// Ids of providers holding a credential: a key, an active login, or a set secret field.
pub fn credentialed_provider_ids(auth: Option<&AuthStatus>) -> HashSet<String> {
    auth.into_iter()
        .flat_map(AuthStatus::all)
        .filter(|p| p.oauth_active || p.key_set || p.fields.iter().any(|f| f.secret && f.set))
        .map(|p| p.id.clone())
        .collect()
}

/// How many chat-model providers are configured, excluding the non-model ones.
pub fn configured_provider_count(auth: Option<&AuthStatus>) -> usize {
    auth.into_iter()
        .flat_map(AuthStatus::all)
        .filter(|p| !excluded(p) && provider_configured(p))
        .count()
}

/// A tile's badge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TileBadge {
    /// Text as the TypeScript writes it (CSS shows it upper-case).
    pub text: String,
    /// Shown in the green "ok" color.
    pub ok: bool,
}

/// The badge of a tile; `n_accounts` is the provider's named-account count (P-ACCT.1).
pub fn tile_badge(p: &HubProvider, n_accounts: usize) -> TileBadge {
    if n_accounts > 1 {
        TileBadge {
            text: format!("{n_accounts} accounts"),
            ok: true,
        }
    } else if p.configured {
        TileBadge {
            text: "connected".to_owned(),
            ok: true,
        }
    } else {
        let text = if p.oauth_only {
            "sign in"
        } else if p.can_oauth {
            "sign in / key"
        } else {
            "add key"
        };
        TileBadge {
            text: text.to_owned(),
            ok: false,
        }
    }
}

/// The notice at the top of the hub (`app.ts` `providerQuotaNotice`), as paragraphs; the first
/// is the bold heading, `**` marks bold words. The plan and usage links are the last paragraphs.
pub const QUOTA_NOTICE: [&str; 4] = [
    "Subscriptions are not unlimited agent time.",
    "Entry subscriptions around **$20-30/month** have limited allowances for agentic use. Long-running or parallel jobs can exhaust them quickly; model, context and tool use affect consumption. Prices and limits vary by plan and region.",
    "The provider controls subscription allowance. **LUCID cannot raise or reset it.** Check the provider's usage page before a large job, and wait for a reset or review its upgrade/credit options if needed.",
    "**API keys use separate metered billing and rate limits**, not an unlimited extension of your subscription. A failed turn is not automatically a quota issue: check the actual error for authentication, connectivity, LUCID/tool failures or provider limits.",
];

/// The plan and usage links under [`QUOTA_NOTICE`]: (label, url).
pub const QUOTA_LINKS: [(&str, &str); 6] = [
    (
        "OpenAI plan guidance",
        "https://help.openai.com/en/articles/11369540-using-codex-with-your-chatgpt-plan",
    ),
    ("ChatGPT plans", "https://chatgpt.com/pricing"),
    ("Codex usage", "https://chatgpt.com/codex/settings/usage"),
    (
        "Claude plan guidance",
        "https://support.claude.com/en/articles/11145838-use-claude-code-with-your-pro-or-max-plan",
    ),
    ("Claude plans", "https://claude.ai/upgrade"),
    ("Claude usage", "https://claude.ai/settings/usage"),
];

/// The hint over a provider's card (`app.ts` `PROV_HINTS`), as plain text. The link targets
/// show as their host names, as the TypeScript's link text does.
pub fn prov_hint(id: &str) -> Option<&'static str> {
    Some(match id {
        "typesafe" => {
            "Jev, TypeSafe AI's hosted System One judgment model (no released weights; API only). Get your key at console.typesafe.ai. A judgment sends conversation text and tool output to api.typesafe.ai, so under AskSage lockdown LUCID pins judgments to your gov-routed models instead."
        }
        "elevenlabs" => {
            "Cloud voice (paid) for read-aloud, the podcast, and speech-to-text. Get your key at elevenlabs.io/app/settings/api-keys. Billed per character: a brief/AAR narration (~2-3k chars) runs ~$0.10-$0.30; one reply is a few cents. Audio leaves the device, so for air\u{2011}gap/DoD use offline Whisper / Kokoro below."
        }
        "openai" => {
            "OAuth signs in your ChatGPT / Codex subscription (those models). If the browser sign-in never comes back (a blocked localhost callback, a proxy answering 403), use Connect with a device code: LUCID shows a short code you type on OpenAI's device page. For the full commercial catalog - gpt-4o, o-series - add an OPENAI_API_KEY below."
        }
        "google" => {
            "Paste a GEMINI_API_KEY from Google AI Studio for the pay-as-you-go Gemini catalog; there is no sign-in on this card. Have a personal Google AI Pro / Ultra subscription? Use the Antigravity card instead. Workspace / Enterprise accounts use the Gemini Enterprise card."
        }
        "google-ai-ultra" => {
            "Google's pilot for a personal Google AI Ultra plan (a personal @gmail.com account; not Workspace, Education or AI Ultra for Business): Gemini 4 Neon, Carbon and Hydrogen plus 3.5 Flash-Lite from a small monthly allowance separate from Antigravity, through January 9, 2027. Requests follow Google's Unpaid Services Terms (Google may use and review them), so keep confidential code and CUI off it; CUI lockdown refuses it. For work code use a Gemini API key on the Gemini card."
        }
        "antigravity-cli" => {
            "For a personal Google AI Pro / Ultra account. It signs in through Google's official Antigravity CLI and needs no Google Cloud project. Click sign in, read and accept the account-risk warning, finish in your browser, then paste the authorization code (or the address the page ends on) here. A Gemini API key goes on the Gemini card; Workspace / Enterprise accounts use the Gemini Enterprise card."
        }
        "anthropic" => {
            "OAuth signs in your Claude subscription. For pay-as-you-go API access, add an ANTHROPIC_API_KEY below."
        }
        "xai" => {
            "OAuth signs in via your X / xAI account. Which Grok models are available depends on your plan (Premium+, SuperGrok, or API). If models appear but return empty replies, check your subscription at console.x.ai."
        }
        "github-copilot" => {
            "OAuth signs in your GitHub Copilot subscription (Individual, or the Business / Enterprise add-on many orgs enable on their plan) and enables its model catalog - GPT, Claude and Gemini families via Copilot. Device-code flow: click Connect, then paste the code shown in the browser. On a self-hosted GitHub Enterprise, enter your GHE domain when prompted (blank = github.com)."
        }
        "azure" => {
            "Azure OpenAI (your Microsoft tenant's own deployments). Set Resource name (or a full base URL), then choose the Sign-in: an API key pasted above, or Microsoft Entra ID with no key at all: the VM's managed identity (enter a client ID only for a user-assigned identity) or your Azure CLI login (az login as the user LUCID runs as). Entra needs the Cognitive Services OpenAI User role on the resource; LUCID keeps the short-lived token in memory and renews it before it expires. API version defaults to v1; use the deployment map only if your Azure deployment names differ from the model ids."
        }
        "google-vertex" => {
            "Gemini Enterprise - Google's current name for the enterprise Gemini backend formerly called Vertex AI. For the OAuth path, leave the key box blank and sign in with Google Cloud: run gcloud auth application-default login in your terminal (or point to a service-account JSON), then set the project + location below - omp picks up those credentials automatically. A GOOGLE_CLOUD_API_KEY in the key box is the non-OAuth alternative. This is the enterprise-governed path for Workspace / Enterprise accounts, distinct from the consumer AI Studio key on the Gemini card; a personal Google AI Pro / Ultra account uses the Antigravity card instead."
        }
        "perplexity" => {
            "Paste a Perplexity API key for Sonar models. (Pro/Max OAuth is interactive email-OTP - it can't run through this app, so use a key here.)"
        }
        _ => return None,
    })
}
