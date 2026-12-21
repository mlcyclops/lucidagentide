// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/account_policy.ts: pure named-provider-account policy.

use crate::jsutil::{is_js_ws, utf16_len};

/// The disabled_cause LUCID owns.
pub const LUCID_INACTIVE_CAUSE: &str = "lucid:inactive-account";
pub const LEGACY_KEY_ACCOUNT_ID: &str = "key:legacy";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountKind {
    Key,
    Oauth,
}

impl AccountKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            AccountKind::Key => "key",
            AccountKind::Oauth => "oauth",
        }
    }
}

impl std::str::FromStr for AccountKind {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        match s {
            "key" => Ok(AccountKind::Key),
            "oauth" => Ok(AccountKind::Oauth),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StoredAccount {
    pub id: String,
    pub name: String,
    pub kind: AccountKind,
    pub key: Option<String>,
    pub identity_key: Option<String>,
    pub created_at: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AccountView {
    pub id: String,
    pub name: String,
    pub kind: AccountKind,
    pub active: bool,
    pub identity: Option<String>,
    pub key_last4: Option<String>,
    pub parked: Option<bool>,
    pub removable: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OauthRowLite {
    pub identity_key: Option<String>,
    pub disabled_cause: Option<String>,
}

pub fn oauth_account_id(identity_key: Option<&str>) -> String {
    format!("oauth:{}", identity_key.unwrap_or("unknown"))
}

pub fn identity_label(identity_key: Option<&str>) -> String {
    match identity_key {
        None | Some("") => "signed-in account".to_string(),
        Some(k) => match k.find(':') {
            Some(i) if i > 0 => k[i + 1..].to_string(),
            _ => k.to_string(),
        },
    }
}

#[derive(Debug, Clone, Default)]
pub struct DeriveArgs {
    pub oauth_rows: Vec<OauthRowLite>,
    pub stored: Vec<StoredAccount>,
    pub legacy_key: Option<String>,
    pub active_id: Option<String>,
}

/// JS slice(-4) counts UTF-16 code units; kept.
fn last4(s: &str) -> String {
    crate::jsutil::utf16_tail(s, 4)
}

pub fn derive_accounts(args: &DeriveArgs) -> Vec<AccountView> {
    // insertion-ordered map
    let mut by_identity: Vec<(String, bool)> = Vec::new();
    for r in &args.oauth_rows {
        let id = oauth_account_id(r.identity_key.as_deref());
        let parked = r.disabled_cause.as_deref() == Some(LUCID_INACTIVE_CAUSE);
        match by_identity.iter_mut().find(|(k, _)| *k == id) {
            Some(e) => e.1 = e.1 && parked,
            None => by_identity.push((id, parked)),
        }
    }
    let mut names: Vec<(&str, &str)> = Vec::new();
    for a in args.stored.iter().filter(|a| a.kind == AccountKind::Oauth) {
        match names.iter_mut().find(|(k, _)| *k == a.id) {
            Some(e) => e.1 = &a.name,
            None => names.push((&a.id, &a.name)),
        }
    }
    let mut views: Vec<AccountView> = Vec::new();
    for (id, parked) in &by_identity {
        let ik = &id["oauth:".len()..];
        let label = identity_label(if ik == "unknown" { None } else { Some(ik) });
        let name = names
            .iter()
            .find(|(k, _)| k == id)
            .map(|(_, n)| n.to_string())
            .unwrap_or_else(|| label.clone());
        views.push(AccountView {
            id: id.clone(),
            kind: AccountKind::Oauth,
            active: false,
            parked: Some(*parked),
            removable: true,
            identity: Some(label),
            name,
            key_last4: None,
        });
    }
    let key_accounts: Vec<&StoredAccount> = args
        .stored
        .iter()
        .filter(|a| a.kind == AccountKind::Key)
        .collect();
    for a in &key_accounts {
        views.push(AccountView {
            id: a.id.clone(),
            name: a.name.clone(),
            kind: AccountKind::Key,
            active: false,
            identity: None,
            key_last4: a.key.as_deref().filter(|k| !k.is_empty()).map(last4),
            parked: None,
            removable: true,
        });
    }
    let legacy = args.legacy_key.as_deref().filter(|k| !k.is_empty());
    if let Some(lk) = legacy
        && !key_accounts.iter().any(|a| a.key.as_deref() == Some(lk))
    {
        views.push(AccountView {
            id: LEGACY_KEY_ACCOUNT_ID.to_string(),
            name: "API key".to_string(),
            kind: AccountKind::Key,
            active: false,
            identity: None,
            key_last4: Some(last4(lk)),
            parked: None,
            removable: true,
        });
    }
    let mut active_id: Option<String> = args
        .active_id
        .as_ref()
        .filter(|a| !a.is_empty() && views.iter().any(|v| &v.id == *a))
        .cloned();
    if active_id.is_none() {
        active_id = views
            .iter()
            .find(|v| v.kind == AccountKind::Oauth && v.parked != Some(true))
            .map(|v| v.id.clone());
    }
    if active_id.is_none()
        && let Some(lk) = legacy
    {
        active_id = key_accounts
            .iter()
            .find(|a| a.key.as_deref() == Some(lk))
            .map(|a| a.id.clone())
            .or_else(|| {
                views
                    .iter()
                    .any(|v| v.id == LEGACY_KEY_ACCOUNT_ID)
                    .then(|| LEGACY_KEY_ACCOUNT_ID.to_string())
            });
    }
    for v in &mut views {
        v.active = Some(&v.id) == active_id.as_ref();
    }
    views.sort_by(|a, b| {
        use std::cmp::Ordering::*;
        if a.kind == b.kind {
            (a.parked == Some(true)).cmp(&(b.parked == Some(true)))
        } else if a.kind == AccountKind::Oauth {
            Less
        } else {
            Greater
        }
    });
    views
}

#[derive(Debug, Clone, PartialEq)]
pub struct SwitchTarget {
    pub id: String,
    pub name: String,
    pub kind: AccountKind,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SwitchOffer {
    pub provider_id: String,
    pub from: Option<String>,
    pub to: SwitchTarget,
}

pub fn switch_offer(provider_id: &str, accounts: &[AccountView]) -> Option<SwitchOffer> {
    let others: Vec<&AccountView> = accounts.iter().filter(|a| !a.active).collect();
    let to = others
        .iter()
        .find(|a| a.kind == AccountKind::Oauth)
        .or(others.first())?;
    Some(SwitchOffer {
        provider_id: provider_id.to_string(),
        from: accounts.iter().find(|a| a.active).map(|a| a.name.clone()),
        to: SwitchTarget {
            id: to.id.clone(),
            name: to.name.clone(),
            kind: to.kind,
        },
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActiveRow {
    pub identity_key: Option<String>,
    pub updated_at: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KeepIdentity {
    pub identity_key: Option<String>,
}

pub fn one_active_keep(active: &[ActiveRow], active_id: Option<&str>) -> Option<KeepIdentity> {
    let mut seen: Vec<&Option<String>> = Vec::new();
    for r in active {
        if !seen.contains(&&r.identity_key) {
            seen.push(&r.identity_key);
        }
    }
    if seen.len() < 2 {
        return None;
    }
    let pinned = active
        .iter()
        .find(|r| Some(oauth_account_id(r.identity_key.as_deref()).as_str()) == active_id);
    let keep =
        match pinned {
            Some(p) => p,
            None => active.iter().skip(1).fold(&active[0], |a, r| {
                if r.updated_at > a.updated_at { r } else { a }
            }),
        };
    Some(KeepIdentity {
        identity_key: keep.identity_key.clone(),
    })
}

pub fn valid_account_name(name: &str) -> Option<String> {
    let mut out = String::new();
    let mut pending = false;
    for c in name.trim_matches(is_js_ws).chars() {
        if is_js_ws(c) {
            pending = true;
        } else {
            if pending {
                out.push(' ');
                pending = false;
            }
            out.push(c);
        }
    }
    let len = utf16_len(&out);
    (len > 0 && len <= 48 && !out.contains(['\r', '\n', '<', '>'])).then_some(out)
}
