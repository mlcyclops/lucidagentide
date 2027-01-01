// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `network-rules`: the network whitelist and the posture, the routes of `desktop/dev.ts` over
//! [`lucid_policy::network_whitelist`]. Every change is made under the lock of the file, which the TypeScript engine
//! takes too (`editWhitelist` of `desktop/network_whitelist.ts`).
//! It also answers whether the preview frame may load a remote address, over the same files.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use hyper::StatusCode;
use lucid_policy::egress_policy::{
    EgressVerdict, clamp_posture, decide_egress, egress_allow_all_managed, load_egress,
};
use lucid_policy::managed_config::{
    ManagedEgressPolicy, PolicySources, load_policy, managed_policy_now,
};
use lucid_policy::network_whitelist::{
    PartialEgressPosture, WhitelistContext, WhitelistStore, edit_whitelist, entries_value,
    load_whitelist, remove_entry, sanitize_store, set_posture, upsert_entry,
};
use serde_json::{Value, json};

use crate::local::{Asked, Local, Outcome, body_json, js_string};
use crate::workspace::Workspace;

/// Answers about a name's address that only a newer engine asks for. A body that names them is read without them, as
/// the TypeScript engine reads it.
const NOT_TAKEN: [&str; 3] = ["localAddress", "loopbackAddress", "noLookup"];

/// The network rules of one user.
#[derive(Debug)]
pub struct NetworkRules {
    whitelist: PathBuf,
    egress: PathBuf,
    /// `None` is this machine's policy.
    policy: Option<PolicySources>,
    workspace: Workspace,
}

impl NetworkRules {
    /// The files are in `<home>/.omp`. `folder` is the TypeScript engine's and `settings` the settings file. `policy` is
    /// other sources than this machine's, for a test.
    #[must_use]
    pub fn new(
        home: &Path,
        folder: &Path,
        settings: PathBuf,
        policy: Option<PolicySources>,
    ) -> Self {
        let omp = home.join(".omp");
        Self {
            whitelist: omp.join("lucid-whitelist.json"),
            egress: omp.join("lucid-egress.json"),
            policy,
            workspace: Workspace::new(home.to_path_buf(), folder.to_path_buf(), settings),
        }
    }

    /// Whether a remote address may load in the preview frame without a question.
    fn egress_check(&self, asked: &Asked<'_>) -> Outcome {
        let url = asked.param("url").unwrap_or_default();
        let allow = !url.is_empty()
            && decide_egress(
                &url,
                &WhitelistContext::default(),
                self.managed().as_ref(),
                &load_whitelist(&self.whitelist),
                &load_egress(&self.egress),
            )
            .verdict
                == EgressVerdict::Allow;
        Outcome::data(&json!({ "allow": allow }))
    }

    fn managed(&self) -> Option<ManagedEgressPolicy> {
        // Read at every question, Group Policy too, as `managedPolicyNow` does.
        let loaded = self
            .policy
            .as_ref()
            .map_or_else(managed_policy_now, load_policy);
        loaded.policy.config()?.egress_policy()
    }

    fn change(
        &self,
        change: impl FnOnce(WhitelistStore) -> WhitelistStore,
    ) -> Result<WhitelistStore, Outcome> {
        edit_whitelist(&self.whitelist, change).map_err(|e| Outcome::failed(&e))
    }

    fn list(&self) -> Outcome {
        let store = load_whitelist(&self.whitelist);
        Outcome::json(&json!({
            "ok": true,
            "data": entries_value(&store),
            "unreadable": store.unreadable,
        }))
    }

    fn save(&self, body: &[u8]) -> Result<Outcome, Outcome> {
        let mut entry = object(body_json(body)?)?;
        for key in NOT_TAKEN {
            entry.remove(key);
        }
        let id = match entry.get("id").and_then(Value::as_str) {
            Some(id) if !id.is_empty() => id.to_owned(),
            _ => new_id()?,
        };
        // A project-scoped entry binds to this workspace.
        let unnamed = match entry.get("project") {
            None | Some(Value::Null | Value::Bool(false)) => true,
            Some(Value::String(s)) => s.is_empty(),
            Some(Value::Number(n)) => n.as_f64() == Some(0.0),
            Some(_) => false,
        };
        if unnamed && entry.get("scope").and_then(Value::as_str) == Some("project") {
            let here = self.workspace.current().map_err(|e| Outcome::failed(&e))?;
            entry.insert("project".to_owned(), here.to_string_lossy().into());
        }
        entry.insert("id".to_owned(), id.clone().into());
        // The one sanitizer of the file reads the entry: one it does not take changes nothing.
        let raw = lucid_policy::json::Value::parse(&json!({ "entries": [entry] }).to_string())
            .map_err(|e| Outcome::failed(&e))?;
        let read = sanitize_store(&raw).entries.into_iter().next();
        let saved = self.change(|store| match &read {
            Some(entry) => upsert_entry(&store, entry),
            None => store,
        })?;
        let entries = entries_value(&saved);
        let found = entries
            .as_array()
            .and_then(|all| all.iter().find(|e| e["id"] == id.as_str()));
        Ok(Outcome::data(&found))
    }

    fn remove(&self, body: &[u8]) -> Result<Outcome, Outcome> {
        let body = object(body_json(body)?)?;
        let id = js_string(body.get("id"));
        self.change(|store| remove_entry(&store, &id))?;
        Ok(Outcome::json(&json!({ "ok": true })))
    }

    fn posture(&self, method: &str, body: &[u8]) -> Result<Outcome, Outcome> {
        if method == "POST" {
            let body = object(body_json(body)?)?;
            let patch = PartialEgressPosture {
                allow_all: body.get("allowAll").and_then(Value::as_bool),
                allow_web_search: body.get("allowWebSearch").and_then(Value::as_bool),
            };
            self.change(|store| set_posture(&store, &patch))?;
        }
        let whitelist = load_whitelist(&self.whitelist);
        let egress_unreadable = load_egress(&self.egress).unreadable;
        let managed = self.managed();
        let effective = (!whitelist.unreadable && !egress_unreadable)
            .then(|| clamp_posture(whitelist.posture, managed.as_ref()));
        let unreadable: Vec<String> = [
            (whitelist.unreadable, &self.whitelist),
            (egress_unreadable, &self.egress),
        ]
        .into_iter()
        .filter(|(bad, _)| *bad)
        .map(|(_, path)| path.to_string_lossy().into_owned())
        .collect();
        Ok(Outcome::data(&json!({
            "allowAll": effective.is_some_and(|p| p.allow_all),
            "allowWebSearch": effective.is_some_and(|p| p.allow_web_search),
            "managedLocked": egress_allow_all_managed(managed.as_ref()),
            "unreadable": unreadable,
        })))
    }
}

/// The object a body is. Reading a property of `null` throws in the engine; any other value has none of the names.
fn object(body: Value) -> Result<serde_json::Map<String, Value>, Outcome> {
    match body {
        Value::Null => Err(Outcome::failed(&"the body is null")),
        Value::Object(map) => Ok(map),
        _ => Ok(serde_json::Map::new()),
    }
}

/// `wl_<time>_<number>`, both in base 36.
fn new_id() -> Result<String, Outcome> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| Outcome::failed(&e))?;
    let mut random = [0_u8; 4];
    getrandom::fill(&mut random).map_err(|e| Outcome::failed(&e))?;
    Ok(format!(
        "wl_{}_{}",
        base36(now.as_millis()),
        base36(u128::from(u32::from_le_bytes(random) % 1_000_000))
    ))
}

fn base36(mut n: u128) -> String {
    let mut digits = Vec::new();
    loop {
        let digit = u32::try_from(n % 36).unwrap_or_default();
        digits.push(char::from_digit(digit, 36).unwrap_or('0'));
        n /= 36;
        if n == 0 {
            return digits.into_iter().rev().collect();
        }
    }
}

impl Local for NetworkRules {
    fn group(&self) -> &'static str {
        "network-rules"
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        let outcome = match (asked.method, asked.path) {
            ("POST", "/api/whitelist") => self.save(body),
            (_, "/api/whitelist") => Ok(self.list()),
            ("POST", "/api/whitelist/remove") => self.remove(body),
            (method, "/api/whitelist/posture") => self.posture(method, body),
            (_, "/api/preview/egress-check") => Ok(self.egress_check(asked)),
            _ => Err(Outcome::error(StatusCode::NOT_FOUND, "not found")),
        };
        outcome.unwrap_or_else(|refused| refused)
    }
}
