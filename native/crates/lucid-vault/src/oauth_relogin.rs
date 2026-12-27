// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Notices a sign-in that used to work and no longer does (port of `oauth_relogin.ts`, P-AUTH.RELOGIN1).
//!
//! A subscription login lives in omp's vault as an `auth_credentials` row. omp soft-disables it on a
//! definitive refresh failure, or it vanishes altogether, so LUCID remembers every provider it has seen
//! signed in. A deliberate sign-out is never a re-login prompt. The model the user was on when the
//! provider went away is remembered as `displaced`, so signing back in can put them back on it.

use std::collections::{BTreeMap, BTreeSet};

use lucid_policy::account_policy::LUCID_INACTIVE_CAUSE;

use crate::js::utf16_head;

/// The vault columns the re-login check reads.
#[derive(Clone, PartialEq, Eq)]
pub struct VaultRowLite {
    /// omp provider id.
    pub provider: String,
    /// `oauth` or `api_key`.
    pub credential_type: String,
    /// Why the row is disabled. omp stores a sign-in server's response here.
    pub disabled_cause: Option<String>,
}

impl VaultRowLite {
    /// The cause of a disabled row; an empty one is falsy in TS, so the row counts as active.
    fn cause(&self) -> Option<&str> {
        self.disabled_cause.as_deref().filter(|c| !c.is_empty())
    }
}

impl std::fmt::Debug for VaultRowLite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VaultRowLite")
            .field("provider", &self.provider)
            .field("credential_type", &self.credential_type)
            .field("disabled", &self.cause().is_some())
            .finish_non_exhaustive()
    }
}

/// What LUCID remembers across launches (`settings_store` `oauthMemory`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OauthMemory {
    /// `oauthId`s LUCID has seen with an active OAuth credential.
    pub seen: Vec<String>,
    /// `oauthId` to the model the user was on when that provider's sign-in was lost.
    pub displaced: BTreeMap<String, String>,
}

/// Why a provider needs a new sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring a fixed TS string union"
)]
pub enum ReloginReason {
    /// `expired`: the row was disabled by a failed refresh.
    Expired,
    /// `missing`: the row is gone.
    Missing,
}

/// A provider needs the user to sign in again.
#[derive(Clone, PartialEq, Eq)]
pub struct ReloginNeed {
    /// Why.
    pub reason: ReloginReason,
    /// The first 240 UTF-16 units of the failure cause.
    pub detail: Option<String>,
}

impl std::fmt::Debug for ReloginNeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReloginNeed")
            .field("reason", &self.reason)
            .finish_non_exhaustive()
    }
}

/// The fields of one `ProviderAuth` card (`auth_status.ts`) this module reads and writes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderSignIn {
    /// OAuth provider id; empty for a key-only provider.
    pub oauth_id: String,
    /// The card offers OAuth.
    pub can_oauth: bool,
    /// A sign-in is active.
    pub oauth_active: bool,
    /// Set by [`annotate_relogin`]: needs a sign-in.
    pub relogin: Option<ReloginNeed>,
    /// Set by [`annotate_relogin`]: the model to go back to.
    pub restore_model: Option<String>,
}

fn contains_any(text: &str, needles: &[&str]) -> bool {
    // The JS regexes use the `i` flag without `u`: only ASCII letters fold onto ASCII.
    let t = text.to_ascii_lowercase();
    needles.iter().any(|n| t.contains(n))
}

/// Causes that mean the user (or LUCID on their behalf) took the login away on purpose.
fn is_intentional(cause: &str) -> bool {
    cause == LUCID_INACTIVE_CAUSE
        || contains_any(cause, &["deleted by user", "logged out", "logout"])
}

/// omp's definitive-failure vocabulary plus the cause prefixes it writes on a failed refresh.
fn is_failure(cause: &str) -> bool {
    contains_any(
        cause,
        &[
            "refresh failed",
            "invalid_grant",
            "invalid_token",
            "revoked",
            "unauthorized",
            "unauthorised",
            "expired",
        ],
    )
}

fn oauth_rows<'a>(
    rows: &'a [VaultRowLite],
    oauth_id: &'a str,
) -> impl Iterator<Item = &'a VaultRowLite> + Clone {
    rows.iter()
        .filter(move |r| r.provider == oauth_id && r.credential_type == "oauth")
}

/// The provider prefix of a model id (`anthropic/claude-opus-5-5` gives `anthropic`).
pub fn model_provider(model: &str) -> &str {
    model.split_once('/').map_or("", |(provider, _)| provider)
}

/// Does `oauth_id` need the user to sign in again? `None` when it is signed in, was signed out on
/// purpose, or was never signed in here.
pub fn relogin_need(
    oauth_id: &str,
    rows: &[VaultRowLite],
    memory: &OauthMemory,
) -> Option<ReloginNeed> {
    if oauth_id.is_empty() {
        return None;
    }
    let mine = oauth_rows(rows, oauth_id);
    if mine.clone().any(|r| r.cause().is_none()) {
        return None;
    }
    let mut causes = mine.filter_map(VaultRowLite::cause);
    if causes.clone().any(is_intentional) {
        return None;
    }
    if let Some(failed) = causes.find(|c| is_failure(c)) {
        return Some(ReloginNeed {
            reason: ReloginReason::Expired,
            detail: Some(utf16_head(failed, 240).to_owned()),
        });
    }
    memory
        .seen
        .iter()
        .any(|s| s == oauth_id)
        .then_some(ReloginNeed {
            reason: ReloginReason::Missing,
            detail: None,
        })
}

/// The memory after observing the vault once, or `None` when nothing changed, so the caller can skip the
/// settings write. `current` holds the models the user is on (chosen, then last used).
pub fn observe_oauth(
    cards: &[ProviderSignIn],
    rows: &[VaultRowLite],
    memory: &OauthMemory,
    current: &[&str],
) -> Option<OauthMemory> {
    let mut seen: BTreeSet<&str> = memory.seen.iter().map(String::as_str).collect();
    let mut displaced = memory.displaced.clone();
    let mut changed = false;
    for card in cards {
        let id = card.oauth_id.as_str();
        if !card.can_oauth || id.is_empty() {
            continue;
        }
        let mine = oauth_rows(rows, id);
        if mine.clone().any(|r| r.cause().is_none()) {
            changed |= seen.insert(id);
            continue;
        }
        if mine
            .clone()
            .filter_map(VaultRowLite::cause)
            .any(is_intentional)
        {
            changed |= seen.remove(id);
            changed |= displaced.remove(id).is_some();
            continue;
        }
        if relogin_need(id, rows, memory).is_some()
            && !displaced.contains_key(id)
            && let Some(model) = current.iter().find(|m| model_provider(m) == id)
        {
            displaced.insert(id.to_owned(), (*model).to_owned());
            changed = true;
        }
    }
    changed.then(|| {
        let mut seen: Vec<String> = seen.into_iter().map(str::to_owned).collect();
        // JS `sort()` compares UTF-16 units.
        seen.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        OauthMemory { seen, displaced }
    })
}

/// Forgets providers the user signed out of on purpose. `None` when none of them was remembered.
pub fn forget_oauth(memory: &OauthMemory, oauth_ids: &[&str]) -> Option<OauthMemory> {
    let dropped = |id: &str| oauth_ids.contains(&id);
    if !memory.seen.iter().any(|id| dropped(id)) && !memory.displaced.keys().any(|id| dropped(id)) {
        return None;
    }
    let mut next = memory.clone();
    next.seen.retain(|id| !dropped(id));
    next.displaced.retain(|id, _| !dropped(id));
    Some(next)
}

/// The memory after the renderer restored (or declined) the displaced model for `oauth_id`. `None` when
/// there was none.
pub fn clear_displaced(memory: &OauthMemory, oauth_id: &str) -> Option<OauthMemory> {
    if !memory.displaced.contains_key(oauth_id) {
        return None;
    }
    let mut next = memory.clone();
    next.displaced.remove(oauth_id);
    Some(next)
}

/// Stamps each OAuth card with `relogin` (needs a sign-in) or `restore_model` (signed back in, with a
/// model to go back to).
pub fn annotate_relogin(cards: &mut [ProviderSignIn], rows: &[VaultRowLite], memory: &OauthMemory) {
    for card in cards {
        if !card.can_oauth || card.oauth_id.is_empty() {
            continue;
        }
        if !card.oauth_active
            && let Some(need) = relogin_need(&card.oauth_id, rows, memory)
        {
            card.relogin = Some(need);
        }
        if let Some(model) = memory
            .displaced
            .get(&card.oauth_id)
            .filter(|m| !m.is_empty())
        {
            card.restore_model = Some(model.clone());
        }
    }
}
