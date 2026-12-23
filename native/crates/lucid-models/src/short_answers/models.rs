// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which model a question runs on (`completionModel`, `resolveGovernedModel`).

use std::collections::BTreeSet;

use lucid_policy::lockdown_route::{
    EnclaveProviderRef, LOCKDOWN_NO_ROUTE_ERROR, enclave_provider_set, is_lockdown_routable,
};
use serde_json::Value;

/// The configuration the organization manages.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_enums, reason = "a new answer must be handled")]
pub enum Managed<'a> {
    /// The whole object as it was loaded. Its model lists and its lock are read here.
    Config(&'a Value),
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
    ///
    /// # Errors
    /// A managed model policy that cannot be understood. The host must then answer that there is
    /// no rule.
    pub fn new(facts: ModelFacts<'_>) -> Result<Self, String> {
        let (mut managed_lock, mut allowed, mut denied) = (false, Vec::new(), Vec::new());
        if let Managed::Config(config) = facts.managed {
            let config = config
                .as_object()
                .ok_or("the managed configuration is no object")?;
            managed_lock = flag(config.get("asksageOnly"), "asksageOnly")?;
            match config.get("models") {
                None | Some(Value::Null) => {}
                Some(Value::Object(models)) => {
                    managed_lock |= flag(models.get("asksageOnly"), "models.asksageOnly")?;
                    allowed = list(models.get("allowed"), "models.allowed")?;
                    denied = list(models.get("denied"), "models.denied")?;
                }
                Some(_) => return Err("models in the managed configuration is no object".into()),
            }
        }
        Ok(Self {
            locked: managed_lock || facts.lockdown == Lockdown::On,
            enclave: enclave_provider_set(Some(facts.local_providers), managed_lock),
            allowed,
            denied,
            offered: facts.offered.to_vec(),
            current: facts.current.map(str::to_owned),
        })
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
    entries
        .iter()
        .map(|e| e.as_str().map(str::to_lowercase).ok_or_else(wrong))
        .filter(|e| e.as_ref().map_or(true, |e| !e.is_empty()))
        .collect()
}
