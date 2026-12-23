// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which model a question runs on (`completionModel`, `resolveGovernedModel`).

use std::collections::BTreeSet;

use lucid_policy::lockdown_route::{
    EnclaveProviderRef, LOCKDOWN_NO_ROUTE_ERROR, enclave_provider_set, is_lockdown_routable,
};
use serde_json::{Map, Value};

/// What a policy file may say (`ManagedConfig` in `desktop/managed_config.ts`).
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
    /// wraps it in.
    ///
    /// # Errors
    /// Anything in it that is not known, by its exact name, or that cannot be understood. The host
    /// must then answer that there is no rule.
    pub fn read(config: &Value) -> Result<Self, String> {
        let config = known(config, "the managed configuration", &CONFIG_KEYS)?;
        let mut read = Self {
            locked: flag(config.get("asksageOnly"), "asksageOnly")?,
            allowed: Vec::new(),
            denied: Vec::new(),
        };
        if let Some(models) = config.get("models").filter(|m| !m.is_null()) {
            let models = known(models, "models in the managed configuration", &MODELS_KEYS)?;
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

    /// Whether the model must always be named, so that omp never falls back to its own.
    pub(super) fn restricts(&self) -> bool {
        self.locked || !self.allowed.is_empty() || !self.denied.is_empty()
    }

    fn permits(&self, model: &str) -> bool {
        let id = model.trim().to_lowercase();
        let within = |list: &[String]| list.iter().any(|part| id.contains(part.as_str()));
        !id.is_empty()
            && (!self.locked || is_lockdown_routable(model, &self.enclave))
            && !within(&self.denied)
            && (self.allowed.is_empty() || within(&self.allowed))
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

/// The object, when it has no key but these.
fn known<'a>(
    value: &'a Value,
    what: &str,
    keys: &[&str],
) -> Result<&'a Map<String, Value>, String> {
    let object = value
        .as_object()
        .ok_or_else(|| format!("{what} is no object"))?;
    match object.keys().find(|key| !keys.contains(&key.as_str())) {
        Some(key) => Err(format!("{key:?} in {what} is not known")),
        None => Ok(object),
    }
}

fn flag(value: Option<&Value>, name: &str) -> Result<bool, String> {
    match value {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(on)) => Ok(*on),
        Some(_) => Err(format!(
            "{name} in the managed configuration is no true or false"
        )),
    }
}

fn list(value: Option<&Value>, name: &str) -> Result<Vec<String>, String> {
    let wrong = || format!("{name} in the managed configuration is no list of texts");
    let entries = match value {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(entries)) => entries,
        Some(_) => return Err(wrong()),
    };
    let texts = entries
        .iter()
        .map(|e| e.as_str().map(str::to_lowercase).ok_or_else(wrong))
        .filter(|e| e.as_ref().map_or(true, |e| !e.is_empty()))
        .collect::<Result<Vec<_>, _>>()?;
    if texts.is_empty() && !entries.is_empty() {
        return Err(format!("{name} in the managed configuration names nothing"));
    }
    Ok(texts)
}
