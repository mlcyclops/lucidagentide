// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The models of a session the organization or the `AskSage` lock decides about. What omp makes of
//! them is in `harness/omp/managed_models.ts`.

use std::collections::BTreeMap;

use serde_json::json;

use super::LaunchError;

/// Every role omp has a model for. `tests/omp_real.rs` compares it with omp's own list.
pub const OMP_ROLES: [&str; 16] = [
    "default",
    "smol",
    "slow",
    "vision",
    "plan",
    "commit",
    "tiny",
    "memory",
    "task",
    "advisor",
    "widget",
    "image",
    "web",
    "speech",
    "dictation",
    "judge",
];

/// The models a session may use, whoever names one: a role, an agent file or a call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "a new input must be a compile error at every start"
)]
pub struct Permitted {
    /// `provider/id`, as omp names them
    /// ([`ModelRule::permitted`](crate::short_answers::ModelRule::permitted)). omp's web search is
    /// a model too: `web/exa` here and for the role `web` permits that one service. Without one the
    /// tool answers that no web search model is configured, unless the chat's model searches itself.
    pub models: Vec<String>,
    /// Where a provider is, for one that LUCID set up: the Local Providers. Any other one is at an
    /// address of omp's own catalog or of an extension of LUCID.
    pub addresses: BTreeMap<String, String>,
    /// Roles with a model of their own. Every other one has the chat's.
    pub roles: BTreeMap<String, String>,
}

impl Permitted {
    /// For `managed_models.ts`.
    pub(super) fn to_text(&self) -> Result<String, LaunchError> {
        let named = |m: &String| {
            m.split_once('/')
                .is_some_and(|(p, id)| !p.is_empty() && !id.is_empty())
        };
        if self.models.is_empty() || !self.models.iter().all(named) {
            return Err(LaunchError::Models(
                "the permitted models are none, or one is not named by its provider".into(),
            ));
        }
        Ok(json!({ "models": self.models, "addresses": self.addresses }).to_string())
    }

    /// omp's settings with a permitted model for every role.
    pub(super) fn roles(&self, chat: &str) -> Result<String, LaunchError> {
        let permitted = |model: &str| self.models.iter().any(|m| m == model);
        if let Some((role, model)) = self.roles.iter().find(|(_, model)| !permitted(model)) {
            return Err(LaunchError::Models(format!(
                "the role {role} has {model}, which is not permitted"
            )));
        }
        let first = self.models.first().map_or("", String::as_str);
        let usual = if permitted(chat) { chat } else { first };
        let mut roles: BTreeMap<&str, &str> = OMP_ROLES.map(|role| (role, usual)).into();
        roles.extend(
            self.roles
                .iter()
                .map(|(role, model)| (role.as_str(), model.as_str())),
        );
        Ok(json!({ "modelRoles": roles }).to_string())
    }
}
