// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `sign-in` of the owner table: the accounts and keys of the providers, as `desktop/dev.ts` answers them.
//! Its settings are written through the [`SettingsGroup`] of this program, so it answers only while that one has the
//! group `settings` and passes its requests on otherwise. The provider table is `sign_in_providers.json`, which the
//! tests hold against `desktop/auth_status.ts`.
//!
//! Signing in and out at a provider and `GET /api/auth` are the group `provider-sign-in` ([`ProviderSignIns`]).
//! Removing and switching an account stay with the TypeScript engine: they need the running agent.

mod broker;
mod provider;

pub(crate) use broker::Plan;
pub use provider::ProviderSignIns;
pub(crate) use provider::Seen;

use std::fmt;
use std::sync::{Arc, LazyLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hyper::StatusCode;
use lucid_policy::account_policy::{
    AccountKind, AccountView, DeriveArgs, StoredAccount, derive_accounts, switch_offer,
    valid_account_name,
};
use lucid_session::util::js_trim;
use lucid_settings::change::Object;
use lucid_vault::auth_vault::sqlite::SqliteAuthStore;
use lucid_vault::auth_vault::{
    AuthStore as _, OauthDelete, StoreError, list_oauth_rows, vault_path,
};
use serde_json::{Value, json};
use tokio::sync::watch;

use super::{Answer, Asked, Routed, SettingsGroup, Stop, done, json_answer, refused};
use crate::local::{self, Local, Outcome, js_string};
use crate::log::log;
use crate::owners::{Owner, OwnerTable};

/// What a user is told when the keyring does not answer; the TypeScript engine says no more either.
const NO_KEYS: &str = "the saved keys could not be read";
const KEY_NOT_STORED: &str = "the key could not be stored in the OS vault - nothing was saved";
/// How long the keyring is waited for, as `savedKeysReady` does.
const KEYRING_WAIT: Duration = Duration::from_secs(30);

/// The providers of `auth_status.ts` by section, each with what a row of `/api/auth` says of it without a state.
static PROVIDERS: LazyLock<Vec<(String, Vec<Object>)>> = LazyLock::new(|| {
    let table: Object =
        serde_json::from_str(include_str!("sign_in_providers.json")).expect("the provider table");
    let rows = |list: Value| serde_json::from_value(list).expect("providers");
    table
        .into_iter()
        .map(|(section, list)| (section, rows(list)))
        .collect()
});

/// The group `sign-in`.
pub struct SignIn {
    settings: Arc<SettingsGroup>,
    owners: watch::Receiver<OwnerTable>,
}

impl fmt::Debug for SignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignIn").finish_non_exhaustive()
    }
}

impl SignIn {
    /// The group over the settings that `settings` writes. `owners` says who has the group `settings`.
    #[must_use]
    pub fn new(settings: Arc<SettingsGroup>, owners: watch::Receiver<OwnerTable>) -> Self {
        Self { settings, owners }
    }

    /// Whether the request takes away a key whose variable the TypeScript engine was started with. That engine also
    /// removes the variable from itself, which nobody else can do.
    fn clears_a_variable(&self, path: &str, body: &[u8]) -> bool {
        if path != "/api/auth/key" {
            return false;
        }
        let Ok(Value::Object(body)) = serde_json::from_slice(body) else {
            return false;
        };
        js_string(body.get("key")).is_empty()
            && self.settings.env(&string(body.get("env"))).is_some()
    }
}

impl Local for SignIn {
    fn group(&self) -> &'static str {
        "sign-in"
    }

    fn writes(&self) -> Option<&'static str> {
        Some("settings")
    }

    fn takes(&self, _: &local::Asked<'_>) -> bool {
        let owners = self.owners.borrow();
        owners
            .groups()
            .any(|g| g.name() == "settings" && g.owner() == Owner::Rust)
    }

    fn answer(&self, asked: &local::Asked<'_>, body: &[u8]) -> Outcome {
        if self.clears_a_variable(asked.path, body) {
            return Outcome::Pass;
        }
        let Some(route) = SettingsGroup::route(asked.method, asked.path) else {
            return Outcome::error(StatusCode::NOT_FOUND, "not found");
        };
        let asked = Asked {
            method: asked.method,
            path: asked.path,
            vault_nonce: None,
            vault_auth: None,
            body,
        };
        match self.settings.answer(route, &asked) {
            Answer::Json(body) => Outcome::Data(body.into()),
            Answer::Status(status, body) => Outcome::Status(status, body),
            Answer::Vault(status, body, _) => Outcome::Unstored(status, body.into()),
        }
    }
}

// ---- the parts of a request and of the table ----

/// `String(value)`.
fn string(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_owned(),
        Some(Value::Null) => "null".to_owned(),
        value => js_string(value),
    }
}

fn member<'a>(object: &'a Object, key: &str) -> &'a str {
    object.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn provider(id: &str) -> Option<&'static Object> {
    PROVIDERS
        .iter()
        .flat_map(|(_, list)| list)
        .find(|p| member(p, "id") == id)
}

/// `value.slice(-4)`.
fn last4(value: &str) -> String {
    let units: Vec<u16> = value.encode_utf16().collect();
    String::from_utf16_lossy(&units[units.len().saturating_sub(4)..])
}

// ---- the state ----

/// omp's credential vault.
fn credentials(group: &SettingsGroup) -> SqliteAuthStore {
    SqliteAuthStore::new(vault_path(None, &group.home))
}

/// `savedKeysReady()`: false when the keyring has still not answered after `limit`.
fn keys_ready(group: &SettingsGroup, limit: Duration) -> bool {
    let until = Instant::now() + limit;
    while group.vault.vault().read().waits_for_keyring() {
        if Instant::now() >= until {
            return false;
        }
        thread::sleep(Duration::from_millis(100));
    }
    true
}

fn stored(account: &Value) -> Option<StoredAccount> {
    let account = account.as_object()?;
    let text = |key: &str| account.get(key).and_then(Value::as_str).map(str::to_owned);
    Some(StoredAccount {
        id: text("id")?,
        name: text("name").unwrap_or_default(),
        kind: text("kind")?.parse().ok()?,
        key: text("key"),
        identity_key: text("identityKey"),
        created_at: account
            .get("createdAt")
            .and_then(Value::as_f64)
            .unwrap_or_default(),
    })
}

/// The accounts of one provider, as `accountsSnapshot` derives them.
fn views(values: &Object, store: &SqliteAuthStore, provider: &Object) -> Vec<AccountView> {
    let id = member(provider, "id");
    let of = |key: &str| values.get(key).and_then(|all| all.get(id));
    let legacy_key = values
        .get("keys")
        .and_then(|keys| keys.get(member(provider, "env")))
        .and_then(Value::as_str)
        .filter(|_| !member(provider, "env").is_empty());
    derive_accounts(&DeriveArgs {
        oauth_rows: list_oauth_rows(member(provider, "oauthId"), store),
        stored: of("accounts")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |list| list.iter().filter_map(stored).collect()),
        legacy_key: legacy_key.map(str::to_owned),
        active_id: of("activeAccount")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

/// A row of the snapshot, its members in the order of the original.
fn view(account: &AccountView) -> Value {
    let mut row = Object::new();
    let mut put = |key: &str, value: Value| {
        row.insert(key.to_owned(), value);
    };
    put("id", json!(account.id));
    if account.kind == AccountKind::Oauth {
        put("kind", json!(account.kind.as_str()));
        put("active", json!(account.active));
        put("parked", json!(account.parked == Some(true)));
        put("removable", json!(account.removable));
        put("identity", json!(account.identity));
        put("name", json!(account.name));
    } else {
        put("name", json!(account.name));
        put("kind", json!(account.kind.as_str()));
        put("active", json!(account.active));
        if let Some(last4) = &account.key_last4 {
            put("keyLast4", json!(last4));
        }
        put("removable", json!(account.removable));
    }
    row.into()
}

/// `accountsSnapshot()`: only the providers that have an account.
fn snapshot(group: &SettingsGroup) -> Result<Value, Stop> {
    let values = group.values()?;
    let store = credentials(group);
    let mut out = Object::new();
    for provider in PROVIDERS.iter().flat_map(|(_, list)| list) {
        let views = views(&values, &store, provider);
        if !views.is_empty() {
            let rows = views.iter().map(view).collect();
            out.insert(member(provider, "id").to_owned(), Value::Array(rows));
        }
    }
    Ok(out.into())
}

/// `providerAuth()`: what `/api/auth` answers, without what the TypeScript engine has seen of sign-ins.
fn provider_auth(group: &SettingsGroup) -> Result<Value, Stop> {
    let values = group.values()?;
    let keys = values.get("keys").and_then(Value::as_object);
    let store = credentials(group);
    let value_of = |name: &str| {
        if name.is_empty() {
            return None;
        }
        match keys.and_then(|keys| keys.get(name)) {
            None | Some(Value::Null) => group.env(name),
            Some(value) => value.as_str().filter(|v| !v.is_empty()),
        }
    };
    let row = |provider: &Object| {
        let mut row = provider.clone();
        let fields = row.shift_remove("fields");
        let oauth_id = member(provider, "oauthId");
        let rows = if oauth_id.is_empty() {
            Vec::new()
        } else {
            store.rows(oauth_id).unwrap_or_default()
        };
        let oauth = rows.into_iter().find(|r| {
            r.credential_type == "oauth" && r.disabled_cause.as_deref().is_none_or(str::is_empty)
        });
        row.insert("oauthActive".to_owned(), oauth.is_some().into());
        if let Some(identity) = oauth.and_then(|r| r.identity_key) {
            row.insert("oauthIdentity".to_owned(), identity.into());
        }
        let key = value_of(member(provider, "env"));
        row.insert("keySet".to_owned(), key.is_some().into());
        if let Some(key) = key {
            row.insert("keyLast4".to_owned(), last4(key).into());
        }
        if let Some(Value::Array(mut fields)) = fields {
            for field in fields.iter_mut().filter_map(Value::as_object_mut) {
                let value = value_of(member(field, "env"));
                let secret = field.get("secret") == Some(&Value::Bool(true));
                field.insert("set".to_owned(), value.is_some().into());
                if let Some(value) = value {
                    let (name, shown) = if secret {
                        ("last4", last4(value))
                    } else {
                        ("value", value.to_owned())
                    };
                    field.insert(name.to_owned(), shown.into());
                }
            }
            row.insert("fields".to_owned(), fields.into());
        }
        Value::Object(row)
    };
    let mut out = Object::new();
    for (section, list) in PROVIDERS.iter() {
        out.insert(section.clone(), list.iter().map(row).collect());
    }
    let status = group.vault.vault().status();
    let mut vault = json!({ "custody": status.custody.as_str(), "state": status.state.as_str() });
    if let Some(detail) = status.detail {
        vault["detail"] = detail.into();
    }
    out.insert("vault".to_owned(), vault);
    Ok(out.into())
}

/// The object under `key`, made when there is none.
fn object_in<'a>(values: &'a mut Object, key: &str) -> &'a mut Object {
    let slot = values.entry(key).or_insert_with(|| json!({}));
    if !slot.is_object() {
        *slot = json!({});
    }
    slot.as_object_mut().expect("just made one")
}

/// Appends `account` to the accounts of `provider`.
fn append(values: &mut Object, provider: &str, account: Value) {
    let slot = object_in(values, "accounts")
        .entry(provider)
        .or_insert_with(|| json!([]));
    match slot {
        Value::Array(list) => list.push(account),
        other => *other = json!([account]),
    }
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

// ---- the routes ----

pub(super) fn accounts(group: &SettingsGroup, _: &Asked<'_>) -> Routed {
    if !keys_ready(group, KEYRING_WAIT) {
        return Ok(refused(NO_KEYS));
    }
    Ok(done(snapshot(group)?))
}

pub(super) fn after_limit(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let id = js_string(asked.members()?.get("providerId"));
    let Some(found) = provider(&id) else {
        return Ok(done(Value::Null));
    };
    let views = views(&group.values()?, &credentials(group), found);
    Ok(done(switch_offer(&id, &views).map_or(
        Value::Null,
        |offer| {
            let to = &offer.to;
            json!({
                "providerId": offer.provider_id,
                "from": offer.from,
                "to": { "id": to.id, "name": to.name, "kind": to.kind.as_str() },
            })
        },
    )))
}

pub(super) fn add(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let body = asked.members()?;
    let id = js_string(body.get("providerId"));
    if provider(&id).is_none_or(|p| member(p, "env").is_empty()) {
        return Ok(refused("unknown provider or no key slot"));
    }
    let name = valid_account_name(&js_string(body.get("name")));
    let given = js_string(body.get("key"));
    let key = js_trim(&given);
    let (Some(name), false) = (name, key.is_empty()) else {
        return Ok(refused("invalid name or empty key"));
    };
    let account = json!({
        "id": format!("key:{}", uuid::Uuid::new_v4()),
        "name": name,
        "kind": "key",
        "key": key,
        "createdAt": now(),
    });
    group.listen();
    group.update(|values| append(values, &id, account))?;
    Ok(done(snapshot(group)?))
}

pub(super) fn rename(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let body = asked.members()?;
    let provider = js_string(body.get("providerId"));
    let account = js_string(body.get("accountId"));
    let name = valid_account_name(&js_string(body.get("name")));
    if let Some(name) = name.filter(|_| !provider.is_empty() && !account.is_empty()) {
        group.update(|values| {
            let named = values
                .get_mut("accounts")
                .and_then(|all| all.get_mut(&provider))
                .and_then(Value::as_array_mut)
                .and_then(|list| list.iter_mut().find(|a| a["id"] == account.as_str()));
            if let Some(found) = named {
                found["name"] = name.into();
            } else if let Some(identity) = account.strip_prefix("oauth:") {
                let record = json!({
                    "id": account,
                    "name": name,
                    "kind": "oauth",
                    "identityKey": identity,
                    "createdAt": now(),
                });
                append(values, &provider, record);
            }
        })?;
    }
    Ok(done(snapshot(group)?))
}

pub(super) fn relogin_restored(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let oauth = js_string(asked.members()?.get("oauthId"));
    let _memory = group.oauth_memory();
    group.update(|values| {
        let memory = values.get("oauthMemory");
        let Some(Value::Object(displaced)) = memory.and_then(|m| m.get("displaced")) else {
            return;
        };
        if !displaced.contains_key(&oauth) {
            return;
        }
        let mut displaced = displaced.clone();
        displaced.shift_remove(&oauth);
        let seen = memory.and_then(|m| m.get("seen")).filter(|s| s.is_array());
        let seen = seen.cloned().unwrap_or_else(|| json!([]));
        values.insert(
            "oauthMemory".to_owned(),
            json!({ "seen": seen, "displaced": displaced }),
        );
    })?;
    Ok(done(true.into()))
}

pub(super) fn key(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let body = asked.members()?;
    let env = string(body.get("env"));
    let key = js_string(body.get("key"));
    group.listen();
    let saved = group.update(|values| {
        let keys = object_in(values, "keys");
        if key.is_empty() {
            keys.shift_remove(&env);
        } else {
            keys.insert(env.clone(), key.clone().into());
        }
    });
    if let Err(stop) = saved {
        // Logs why.
        stop.text();
        return Ok(refused(KEY_NOT_STORED));
    }
    // The engine first puts the key into its environment, which the agent gets at its start.
    group.agent.reload_credentials();
    group.agent.restart();
    Ok(done(provider_auth(group)?))
}

const SIGN_OUT_FAILED: &str = "Could not sign out: the credential store did not take the change. Close other programs that use it and try again.";

pub(super) fn logout_all(group: &SettingsGroup, _: &Asked<'_>) -> Routed {
    let memory = group.oauth_memory();
    let removed = match credentials(group).delete_oauth(OauthDelete::All) {
        Ok(removed) => removed,
        Err(StoreError::NotFound) => 0,
        Err(e) => {
            log(format_args!("the sign-ins could not be removed: {e}"));
            return Ok(json_answer(
                &json!({ "ok": false, "error": SIGN_OUT_FAILED }),
            ));
        }
    };
    group.update(|values| {
        let none = json!({ "seen": [], "displaced": {} });
        values.insert("oauthMemory".to_owned(), none);
    })?;
    drop(memory);
    let data = provider_auth(group)?;
    Ok(json_answer(
        &json!({ "ok": true, "data": data, "removed": removed }),
    ))
}

#[cfg(all(test, unix))]
mod tests;
