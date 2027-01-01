// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `model-choice` of the owner table: the model the user picked and the one the chat ran on last
//! (`/api/model/chosen` and `/api/model/last` of `desktop/dev.ts`). Like `sign-in` it answers only while this program
//! has the group `settings`, whose file it writes, and passes its requests on otherwise.

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use lucid_base::model_families::is_local_model;
use lucid_models::local_providers::LocalProviderDef;
use lucid_session::util::js_trim;
use lucid_settings::change::Object;
use serde_json::{Value, json};
use tokio::sync::watch;

use super::SettingsGroup;
use crate::local::{self, Local, Outcome, body_json};
use crate::owners::{Owner, OwnerTable};

/// The group `model-choice`.
pub struct ModelChoice {
    settings: Arc<SettingsGroup>,
    owners: watch::Receiver<OwnerTable>,
}

impl fmt::Debug for ModelChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModelChoice").finish_non_exhaustive()
    }
}

/// `chosenModel()`: a local model that was stored before picks were marked as the user's own counts as no pick.
fn chosen(settings: &Object) -> String {
    let text = |key: &str| {
        settings
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    let value = text("chosenModel");
    if value.is_empty() || text("chosenModelSource") == "user" {
        return value.to_owned();
    }
    let listed = settings.get("localProviders").and_then(Value::as_array);
    let prefixes: HashSet<String> = listed
        .into_iter()
        .flatten()
        .filter_map(LocalProviderDef::from_json)
        .map(|p| p.omp_provider)
        .filter(|p| !p.is_empty())
        .collect();
    if is_local_model(value, &prefixes) {
        String::new()
    } else {
        value.to_owned()
    }
}

/// `setChosenModel`.
fn choose(settings: &mut Object, model: &str) {
    let model = js_trim(model);
    if model.is_empty() {
        settings.remove("chosenModel");
        settings.remove("chosenModelSource");
    } else {
        settings.insert("chosenModel".to_owned(), model.into());
        settings.insert("chosenModelSource".to_owned(), "user".into());
    }
}

impl ModelChoice {
    /// The group over the settings that `settings` writes. `owners` says who has the group `settings`.
    #[must_use]
    pub fn new(settings: Arc<SettingsGroup>, owners: watch::Receiver<OwnerTable>) -> Self {
        Self { settings, owners }
    }
}

impl Local for ModelChoice {
    fn group(&self) -> &'static str {
        "model-choice"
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
        let last = asked.path == "/api/model/last";
        if !last && asked.method == "POST" {
            let value = match body_json(body) {
                Ok(body) => body["value"].as_str().unwrap_or_default().to_owned(),
                Err(answer) => return answer,
            };
            if let Err(e) = self.settings.change(|all| choose(all, &value)) {
                return Outcome::failed(&e);
            }
        }
        let settings = match self.settings.stored() {
            Ok(settings) => settings,
            Err(e) => return Outcome::failed(&e),
        };
        let data = if last {
            settings.get("lastModel").cloned().unwrap_or(json!(""))
        } else {
            chosen(&settings).into()
        };
        Outcome::json(&json!({ "ok": true, "data": data }))
    }
}
