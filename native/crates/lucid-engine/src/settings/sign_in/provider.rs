// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `provider-sign-in` of the owner table: `GET /api/auth`, `/api/auth/oauth`, `oauth-code` and `logout`, as
//! `desktop/dev.ts` answers them. The running sign-in programs and why the last of each failed are this program's
//! memory. What decides whether a sign-in may start, and how omp is started, stays with the TypeScript engine, which
//! is asked for each one (`/internal/auth/broker`). Settings are written through the group `settings`, so every route
//! is lent and goes on unread while that group is not this program's.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hyper::StatusCode;
use lucid_base::child::run_bounded;
use lucid_vault::auth_vault::{
    AuthStore as _, BrokerExit, OauthDelete, StoreError, activate_landed_identity,
    credential_snapshot, landed_identity,
};
use lucid_vault::device_code::vault_provider_for;
use lucid_vault::oauth_failure::{OauthFailures, extract_oauth_failure};
use lucid_vault::oauth_relogin::{
    OauthMemory, ProviderSignIn as Card, ReloginReason, VaultRowLite, annotate_relogin,
    forget_oauth, observe_oauth,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::watch;

use super::broker::{self, Plan, Running, Waits};
use super::{
    KEYRING_WAIT, NO_KEYS, PROVIDERS, SIGN_OUT_FAILED, SettingsGroup, Stop, credentials,
    keys_ready, member, object_in, provider_auth,
};
use crate::internal::InternalCalls;
use crate::local::{self, Local, Outcome};
use crate::log::log;
use crate::owners::{Owner, OwnerTable};

const WAITS: Waits = Waits {
    url: Duration::from_secs(60),
    code: Duration::from_secs(5),
};
/// The Antigravity sign-in first downloads Google's program, so it is waited for this many times as long.
const RISK_GATED: u32 = 4;
const LOGOUT_WAIT: Duration = Duration::from_secs(4);
const LOGOUT_OUTPUT: u64 = 64 * 1024;

/// What the TypeScript engine alone knows for `GET /api/auth`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Seen {
    /// The model the user chose, then the one used last.
    pub current: Vec<String>,
    /// The version that ran before this one, when it is another.
    pub upgraded_from: Option<String>,
}

/// The sign-ins that run, and why the last one of a provider failed.
#[derive(Default)]
struct Memory {
    /// By `oauthId`, the last one started of each.
    running: Mutex<HashMap<String, Arc<Running>>>,
    /// All that have not ended, to end them with this program.
    all: Mutex<Vec<Arc<Running>>>,
    failures: Mutex<OauthFailures>,
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The group `provider-sign-in`.
pub struct ProviderSignIns {
    settings: Arc<SettingsGroup>,
    owners: watch::Receiver<OwnerTable>,
    calls: InternalCalls,
    handle: Handle,
    memory: Arc<Memory>,
    waits: Waits,
}

impl fmt::Debug for ProviderSignIns {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderSignIns").finish_non_exhaustive()
    }
}

/// `String(value)` of a member of a body.
fn string_of(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_owned(),
        Some(Value::Null) => "null".to_owned(),
        other => local::js_string(other),
    }
}

/// `String(value ?? "")`.
fn text_of(value: Option<&Value>) -> String {
    local::js_string(value)
}

fn data(data: &Value) -> Outcome {
    Outcome::json(&json!({ "ok": true, "data": data }))
}

fn refused(error: &str) -> Outcome {
    Outcome::json(&json!({ "ok": false, "error": error }))
}

fn stopped(stop: Stop) -> Outcome {
    refused(stop.text())
}

/// Whether the group `settings` is this program's.
fn settings_here(owners: &watch::Receiver<OwnerTable>) -> bool {
    owners
        .borrow()
        .groups()
        .any(|g| g.name() == "settings" && g.owner() == Owner::Rust)
}

/// `oauthMemory()`.
fn remembered(values: &serde_json::Map<String, Value>) -> OauthMemory {
    let memory = values.get("oauthMemory");
    let seen = memory.and_then(|m| m.get("seen")).and_then(Value::as_array);
    let displaced = memory
        .and_then(|m| m.get("displaced"))
        .and_then(Value::as_object);
    OauthMemory {
        seen: seen.map_or_else(Vec::new, |all| {
            all.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        }),
        displaced: displaced.map_or_else(Default::default, |all| {
            all.iter()
                .filter_map(|(id, model)| Some((id.clone(), model.as_str()?.to_owned())))
                .collect()
        }),
    }
}

fn remember(group: &SettingsGroup, memory: &OauthMemory) -> Result<(), Stop> {
    let value = json!({ "seen": memory.seen, "displaced": memory.displaced });
    group.update(|values| {
        values.insert("oauthMemory".to_owned(), value);
    })
}

impl ProviderSignIns {
    /// The group over the settings that `settings` writes. `owners` says who has the group `settings`.
    ///
    /// # Panics
    /// Outside a Tokio runtime.
    #[must_use]
    pub fn new(
        settings: Arc<SettingsGroup>,
        owners: watch::Receiver<OwnerTable>,
        calls: InternalCalls,
    ) -> Self {
        Self {
            settings,
            owners,
            calls,
            handle: Handle::current(),
            memory: Arc::default(),
            waits: WAITS,
        }
    }

    /// Ends the sign-in programs that still run, so that none outlives this program with the port of its redirect.
    pub fn shut_down(&self) {
        for running in held(&self.memory.all).drain(..) {
            running.kill();
        }
        held(&self.memory.running).clear();
    }

    fn plan(&self, verb: &'static str, body: &Value) -> Result<Plan, Outcome> {
        self.handle
            .block_on(self.calls.auth_broker(verb, body))
            .map_err(|e| {
                log(format_args!("sign-in: {e}"));
                Outcome::error(StatusCode::SERVICE_UNAVAILABLE, "engine_down")
            })
    }

    /// `GET /api/auth`: the providers, with what was seen of their sign-ins.
    fn status(&self) -> Result<Outcome, Stop> {
        let group = &*self.settings;
        if !keys_ready(group, KEYRING_WAIT) {
            return Ok(refused(NO_KEYS));
        }
        let mut auth = provider_auth(group)?;
        let seen = self
            .handle
            .block_on(self.calls.auth_seen())
            .map_err(|e| log(format_args!("sign-in: {e}")))
            .ok();
        let store = credentials(group);
        let mut cards = Vec::new();
        let mut rows = Vec::new();
        for (section, _) in PROVIDERS.iter() {
            let Some(list) = auth.get_mut(section).and_then(Value::as_array_mut) else {
                continue;
            };
            for row in list.iter_mut().filter_map(Value::as_object_mut) {
                let id = member(row, "oauthId").to_owned();
                if id.is_empty() {
                    continue;
                }
                if let Some(failure) = held(&self.memory.failures).get(&id) {
                    let failure = json!({ "message": failure.message, "at": failure.at });
                    row.insert("oauthError".to_owned(), failure);
                }
                rows.extend(store.rows(&id).unwrap_or_default().into_iter().map(|r| {
                    VaultRowLite {
                        provider: id.clone(),
                        credential_type: r.credential_type,
                        disabled_cause: r.disabled_cause,
                    }
                }));
                cards.push(Card {
                    can_oauth: row.get("canOauth") == Some(&Value::Bool(true)),
                    oauth_active: row.get("oauthActive") == Some(&Value::Bool(true)),
                    oauth_id: id,
                    ..Card::default()
                });
            }
        }
        let mut memory = remembered(&group.values()?);
        // Without the models the user is on, a lost sign-in is noted at a later request.
        if let Some(seen) = &seen {
            let current: Vec<&str> = seen.current.iter().map(String::as_str).collect();
            if let Some(next) = observe_oauth(&cards, &rows, &memory, &current) {
                remember(group, &next)?;
                memory = next;
            }
        }
        annotate_relogin(&mut cards, &rows, &memory);
        for (section, _) in PROVIDERS.iter() {
            let Some(list) = auth.get_mut(section).and_then(Value::as_array_mut) else {
                continue;
            };
            for row in list.iter_mut().filter_map(Value::as_object_mut) {
                let id = member(row, "oauthId").to_owned();
                let Some(card) = cards.iter().find(|c| c.oauth_id == id) else {
                    continue;
                };
                if let Some(need) = &card.relogin {
                    let reason = match need.reason {
                        ReloginReason::Expired => "expired",
                        ReloginReason::Missing => "missing",
                    };
                    let mut relogin = json!({ "reason": reason });
                    if let Some(detail) = &need.detail {
                        relogin["detail"] = detail.as_str().into();
                    }
                    row.insert("relogin".to_owned(), relogin);
                }
                if let Some(model) = &card.restore_model {
                    row.insert("restoreModel".to_owned(), model.as_str().into());
                }
            }
        }
        if let Some(version) = seen.and_then(|s| s.upgraded_from) {
            auth["upgradedFrom"] = version.into();
        }
        Ok(data(&auth))
    }

    /// `POST /api/auth/oauth`.
    fn login(&self, body: &Value) -> Outcome {
        let plan = match self.plan("login", body) {
            Ok(plan) => plan,
            Err(answer) => return answer,
        };
        if let Some(why) = &plan.refused {
            return refused(why);
        }
        let not_started =
            |output: &str| data(&json!({ "started": false, "url": "", "output": output }));
        if let Some(why) = &plan.failed {
            return not_started(why);
        }
        let id = plan.oauth_id.clone();
        // A login alias files its credential under the provider it signs in to.
        let vault_id = vault_provider_for(&id);
        let before = credential_snapshot(&vault_id, &credentials(&self.settings));
        held(&self.memory.failures).clear(&vault_id);
        let waits = Waits {
            url: self.waits.url * if plan.risk_gated { RISK_GATED } else { 1 },
            ..self.waits
        };
        let memory = Arc::clone(&self.memory);
        let begun = |running: &Arc<Running>| {
            held(&self.memory.running).insert(id.clone(), Arc::clone(running));
            held(&self.memory.all).push(Arc::clone(running));
        };
        let landing = Landing {
            settings: Arc::clone(&self.settings),
            owners: self.owners.clone(),
            handle: self.handle.clone(),
            id: id.clone(),
            vault_id,
            before,
        };
        let on_end = move |running: &Arc<Running>, exit: BrokerExit, out: &str, err: &str| {
            held(&memory.all).retain(|r| !Arc::ptr_eq(r, running));
            {
                let mut latest = held(&memory.running);
                if latest
                    .get(&landing.id)
                    .is_some_and(|r| Arc::ptr_eq(r, running))
                {
                    latest.remove(&landing.id);
                }
            }
            landing.ended(&memory, exit, out, err);
        };
        match broker::start(plan, waits, begun, on_end) {
            Ok(answer) => match answer.recv() {
                Ok(started) => data(&json!(started)),
                Err(_) => not_started("could not start login"),
            },
            Err(e) => {
                log(format_args!(
                    "the sign-in program of {id} did not start: {e}"
                ));
                not_started("could not start login")
            }
        }
    }

    /// `POST /api/auth/oauth-code`: the code the user copied from the provider's page.
    fn code(&self, body: &Value) -> Outcome {
        let id = string_of(body.get("oauthId"));
        let running = held(&self.memory.running).get(&id).cloned();
        let sent = match running {
            None => json!({ "sent": false, "reason": format!("no broker running for {id}") }),
            Some(running) if running.write_line(&text_of(body.get("code"))) => {
                json!({ "sent": true })
            }
            Some(_) => json!({ "sent": false, "reason": "could not send code" }),
        };
        data(&sent)
    }

    /// `POST /api/auth/logout`.
    fn logout(&self, body: &Value) -> Result<Outcome, Stop> {
        let id = string_of(body.get("oauthId"));
        // omp's own note of it, as far as it goes; removing the row is what signs out.
        match self.plan("logout", body) {
            Ok(plan) => match plan.command() {
                Some(command) => {
                    if let Err(e) = run_bounded(command, LOGOUT_WAIT, LOGOUT_OUTPUT) {
                        log(format_args!("omp logout did not run: {e}"));
                    }
                }
                None => log(format_args!("omp logout did not run")),
            },
            Err(_) => log(format_args!("omp logout did not run")),
        }
        let group = &*self.settings;
        if !id.is_empty() {
            match credentials(group).delete_oauth(OauthDelete::Provider(&id)) {
                Ok(_) | Err(StoreError::NotFound) => {}
                Err(e) => {
                    log(format_args!("the sign-in could not be removed: {e}"));
                    return Ok(refused(SIGN_OUT_FAILED));
                }
            }
        }
        // A sign-out on purpose never asks to sign in again.
        if let Some(next) = forget_oauth(&remembered(&group.values()?), &[&id]) {
            remember(group, &next)?;
        }
        Ok(data(&provider_auth(group)?))
    }
}

/// What is done when a sign-in program has ended.
struct Landing {
    settings: Arc<SettingsGroup>,
    owners: watch::Receiver<OwnerTable>,
    handle: Handle,
    id: String,
    vault_id: String,
    before: Vec<lucid_vault::auth_vault::OauthRowPrint>,
}

impl Landing {
    /// The vault says whether a token landed; the exit code alone does not.
    fn ended(&self, memory: &Memory, exit: BrokerExit, out: &str, err: &str) {
        let _in = self.handle.enter();
        let Self { id, vault_id, .. } = self;
        let store = credentials(&self.settings);
        let after = credential_snapshot(vault_id, &store);
        let Some(landed) = landed_identity(&self.before, &after, exit) else {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            let now = i64::try_from(now.as_millis()).unwrap_or(i64::MAX);
            let why = extract_oauth_failure(out, err, 500);
            held(&memory.failures).record(vault_id, &why, now);
            log(format_args!("the sign-in of {id} left no new credential"));
            return;
        };
        held(&memory.failures).clear(vault_id);
        // The account just signed in to is the provider's one active account.
        let applied = activate_landed_identity(vault_id, landed.identity_key.as_deref(), &store);
        if let Some(why) = &applied.reason {
            log(format_args!(
                "the accounts of {vault_id} were not switched: {why}"
            ));
        }
        let provider = PROVIDERS
            .iter()
            .flat_map(|(_, list)| list)
            .find(|p| member(p, "oauthId") == vault_id);
        if let Some(provider) = provider.filter(|_| settings_here(&self.owners)) {
            let account = format!(
                "oauth:{}",
                landed.identity_key.as_deref().unwrap_or("unknown")
            );
            let provider = member(provider, "id");
            let saved = self.settings.update(|values| {
                object_in(values, "activeAccount").insert(provider.to_owned(), account.into());
            });
            if let Err(stop) = saved {
                log(format_args!(
                    "the active account was not saved: {}",
                    stop.text()
                ));
            }
        }
        log(format_args!(
            "the sign-in of {id} landed, {} other accounts parked",
            applied.parked
        ));
        // The agent that runs built its list of models before.
        self.settings.agent.restart();
    }
}

impl Local for ProviderSignIns {
    fn group(&self) -> &'static str {
        "provider-sign-in"
    }

    fn writes(&self) -> Option<&'static str> {
        Some("settings")
    }

    fn takes(&self, _: &local::Asked<'_>) -> bool {
        settings_here(&self.owners)
    }

    fn answer(&self, asked: &local::Asked<'_>, body: &[u8]) -> Outcome {
        let done = |result: Result<Outcome, Stop>| result.unwrap_or_else(stopped);
        match (asked.method, asked.path) {
            (_, "/api/auth") => done(self.status()),
            ("POST", path) => {
                // The TypeScript engine throws for a body it cannot read and for `null`.
                let body = serde_json::from_slice::<Value>(body).ok();
                let Some(body) = body.filter(|b| !b.is_null()) else {
                    return refused("internal error");
                };
                match path {
                    "/api/auth/oauth" => self.login(&body),
                    "/api/auth/oauth-code" => self.code(&body),
                    "/api/auth/logout" => done(self.logout(&body)),
                    _ => Outcome::error(StatusCode::NOT_FOUND, "not found"),
                }
            }
            _ => Outcome::error(StatusCode::NOT_FOUND, "not found"),
        }
    }
}
