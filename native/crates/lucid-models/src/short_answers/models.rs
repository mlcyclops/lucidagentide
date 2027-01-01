// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which model a question runs on (`completionModel`, `resolveGovernedModel`).

use std::collections::BTreeSet;

use lucid_policy::lockdown_route::{
    EnclaveProviderRef, LOCKDOWN_NO_ROUTE_ERROR, LOCKDOWN_SWITCH_FAILED_ERROR,
    enclave_provider_set, is_lockdown_routable,
};
use serde_json::{Map, Value};

/// What a policy file says (`ManagedConfig` in `desktop/managed_config.ts`): a key that differs
/// from one of these only in case is a slip.
const CONFIG_KEYS: [&str; 18] = [
    "orgName",
    "attribution",
    "asksageOnly",
    "updateChannel",
    "updateFeedUrl",
    "security",
    "logging",
    "models",
    "skillRegistry",
    "collab",
    "workspaceRoots",
    "mcpCatalog",
    "browserRelay",
    "browserRelayExtensionDir",
    "jobs",
    "fleet",
    "features",
    // Named by the original as one to come.
    "mcpServers",
];
const MODELS_KEYS: [&str; 4] = ["asksageOnly", "allowed", "denied", "lock"];

/// What the organization's configuration says about models. [`read`](Self::read) is the only way to
/// one, until the loader is ported and makes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedConfig {
    locked: bool,
    /// Lower case.
    allowed: Vec<String>,
    /// Lower case.
    denied: Vec<String>,
}

impl ManagedConfig {
    /// Read the whole configuration: the object in the policy file, not what `managedConfig()`
    /// wraps it in. A key this version does not know is left alone, as the policy file is read
    /// everywhere else, except under `models`, where it may be a restriction.
    ///
    /// # Errors
    /// The key and what to do, as the user reads it: a key that is a slip for a known one, any
    /// unknown key under `models`, or a value that cannot be understood. The host must answer
    /// [`Host::models`](super::Host::models) with it.
    pub fn read(config: &Value) -> Result<Self, String> {
        let config = object(config, "the managed configuration")?;
        if let Some((key, meant)) = config.keys().find_map(|key| Some((key, slip(key)?))) {
            return Err(format!(
                "the managed configuration has the key {key:?}, which is not read: {meant}"
            ));
        }
        let mut read = Self {
            locked: flag(config.get("asksageOnly"), "asksageOnly")?,
            allowed: Vec::new(),
            denied: Vec::new(),
        };
        if let Some(models) = config.get("models").filter(|m| !m.is_null()) {
            let models = object(models, "models in the managed configuration")?;
            if let Some(key) = models.keys().find(|k| !MODELS_KEYS.contains(&k.as_str())) {
                let meant = meant(&MODELS_KEYS, key).map_or_else(
                    || "update LUCID or ask your administrator".to_owned(),
                    written,
                );
                return Err(format!(
                    "the managed configuration has the key {key:?} under models, which this \
                     version does not know: {meant}"
                ));
            }
            read.locked |= flag(models.get("asksageOnly"), "models.asksageOnly")?;
            read.allowed = list(models.get("allowed"), "models.allowed")?;
            read.denied = list(models.get("denied"), "models.denied")?;
        }
        Ok(read)
    }
}

/// The configuration the organization manages.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_enums, reason = "a new answer must be handled")]
pub enum Managed<'a> {
    /// This one.
    Config(&'a ManagedConfig),
    /// Looked for, and this machine has none. One that cannot be read is not this: then the host
    /// has no rule at all.
    NotManaged,
}

/// The user's lockdown switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a switch")]
pub enum Lockdown {
    /// On.
    On,
    /// Off. A managed lock still holds.
    Off,
}

/// What the rule is made of. Every field has to be named; there is no default.
#[derive(Debug, Clone, Copy)]
#[expect(
    clippy::exhaustive_structs,
    reason = "a new input must be a compile error at every host"
)]
pub struct ModelFacts<'a> {
    /// What the organization manages.
    pub managed: Managed<'a>,
    /// The user's switch.
    pub lockdown: Lockdown,
    /// The Local Providers, for those attested as enclave hosts.
    pub local_providers: &'a [EnclaveProviderRef],
    /// The models omp offers, in its order.
    pub offered: &'a [String],
    /// The chat's model, for a question that names none.
    pub current: Option<&'a str>,
}

/// Which models may answer. [`new`](Self::new) is the only way to one, so a rule always carries the
/// lists of the managed configuration it was made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelRule {
    locked: bool,
    enclave: BTreeSet<String>,
    /// Lower case.
    allowed: Vec<String>,
    /// Lower case.
    denied: Vec<String>,
    offered: Vec<String>,
    current: Option<String>,
}

/// The rule allows no model, for this reason.
#[derive(Debug)]
pub(super) struct NoneAllowed(pub(super) &'static str);

impl ModelRule {
    /// The rule for the settings of now.
    pub fn new(facts: ModelFacts<'_>) -> Self {
        let (managed_lock, allowed, denied) = match facts.managed {
            Managed::Config(c) => (c.locked, c.allowed.clone(), c.denied.clone()),
            Managed::NotManaged => (false, Vec::new(), Vec::new()),
        };
        Self {
            locked: managed_lock || facts.lockdown == Lockdown::On,
            enclave: enclave_provider_set(Some(facts.local_providers), managed_lock),
            allowed,
            denied,
            offered: facts.offered.to_vec(),
            current: facts.current.map(str::to_owned),
        }
    }

    /// Whether the model must always be named, so that omp never falls back to its own. The
    /// chat then starts with [`Models::Managed`](crate::omp_start::Models::Managed).
    pub fn restricts(&self) -> bool {
        self.locked || !self.allowed.is_empty() || !self.denied.is_empty()
    }

    /// The permitted ones of the models omp offers, for
    /// [`Permitted::models`](crate::omp_start::Permitted::models).
    pub fn permitted(&self) -> Vec<String> {
        let offered = self.offered.iter();
        offered.filter(|m| self.permits(m)).cloned().collect()
    }

    fn permits(&self, model: &str) -> bool {
        let id = model.trim().to_lowercase();
        let within = |list: &[String]| list.iter().any(|part| id.contains(part.as_str()));
        !id.is_empty()
            && (!self.locked || is_lockdown_routable(model, &self.enclave))
            && !within(&self.denied)
            && (self.allowed.is_empty() || within(&self.allowed))
    }

    /// The model the chat's next turn has to run on: its own when permitted, else the first
    /// permitted one that omp offers. Ok(None): it may stay on any.
    ///
    /// # Errors
    /// None is permitted, for this reason: the turn must not run.
    pub fn for_turn(&self) -> Result<Option<String>, &'static str> {
        self.choose(None).map_err(|NoneAllowed(why)| why)
    }

    /// Why a turn does not run when omp did not switch to the model of [`for_turn`](Self::for_turn).
    pub fn not_switched(&self) -> &'static str {
        if self.locked {
            LOCKDOWN_SWITCH_FAILED_ERROR
        } else {
            "Could not switch to a model permitted by your organization's policy."
        }
    }

    /// The model to ask for: the one asked for, or the chat's, when permitted, else the first
    /// permitted one that omp offers. Ok(None): omp's own, only without any restriction.
    pub(super) fn choose(&self, asked: Option<&str>) -> Result<Option<String>, NoneAllowed> {
        let asked = asked.filter(|m| !m.is_empty());
        if !self.restricts() {
            return Ok(asked.map(str::to_owned));
        }
        asked
            .or(self.current.as_deref())
            .filter(|m| self.permits(m))
            .or_else(|| {
                let mut offered = self.offered.iter().map(String::as_str);
                offered.find(|m| self.permits(m))
            })
            .map(|m| Some(m.to_owned()))
            .ok_or(NoneAllowed(if self.locked {
                LOCKDOWN_NO_ROUTE_ERROR
            } else {
                "Your organization's model policy permits none of the available models."
            }))
    }
}

/// The one of `keys` that `key` is in another case.
fn meant<'a>(keys: &[&'a str], key: &str) -> Option<&'a str> {
    keys.iter()
        .find(|known| known.eq_ignore_ascii_case(key))
        .copied()
}

fn written(key: &str) -> String {
    format!("ask your administrator to write it {key:?}")
}

/// What to do about a key at the top that was meant to be read; None for one that may be left
/// alone.
fn slip(key: &str) -> Option<String> {
    if CONFIG_KEYS.contains(&key) {
        None
    } else if let Some(known) = meant(&CONFIG_KEYS, key) {
        Some(written(known))
    } else if key.eq_ignore_ascii_case("model") {
        Some(written("models"))
    } else {
        // The wrapper of `managedConfig()`, or a file written like it.
        meant(&["config", "path"], key)
            .map(|_| "ask your administrator to put the settings at the top level".to_owned())
    }
}

fn object<'a>(value: &'a Value, what: &str) -> Result<&'a Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| wrong(&format!("{what} is no object")))
}

/// A value that cannot be understood, and what to do.
fn wrong(problem: &str) -> String {
    format!("{problem}: ask your administrator to correct it")
}

fn flag(value: Option<&Value>, name: &str) -> Result<bool, String> {
    match value {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(on)) => Ok(*on),
        Some(_) => Err(wrong(&format!(
            "{name} in the managed configuration is no true or false"
        ))),
    }
}

/// The entries in lower case, without those of blank text; only `[]` may name nothing.
fn list(value: Option<&Value>, name: &str) -> Result<Vec<String>, String> {
    let no_list = || {
        wrong(&format!(
            "{name} in the managed configuration is no list of texts"
        ))
    };
    let entries = match value {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(entries)) => entries,
        Some(_) => return Err(no_list()),
    };
    let texts = entries
        .iter()
        .map(|e| e.as_str().map(str::to_lowercase).ok_or_else(no_list))
        .filter(|e| e.as_ref().map_or(true, |e| !e.trim().is_empty()))
        .collect::<Result<Vec<_>, _>>()?;
    if texts.is_empty() && !entries.is_empty() {
        return Err(wrong(&format!(
            "{name} in the managed configuration names nothing"
        )));
    }
    Ok(texts)
}
