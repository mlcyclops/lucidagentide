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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
