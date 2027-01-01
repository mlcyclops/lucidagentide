// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The credential environment of the engine, resolved from its vault (port of `desktop/vault_env.ts`,
//! P-VAULT-V2.1, ADR-0474). `cred_env` holds the plan of the names; this module applies it:
//!
//! - Figma, git, embeddings, Creator endpoints and targets: one variable each; beside a git token the host it
//!   was saved for.
//! - Local Providers: `models.yml` is rewritten and `LUCID_LP_<ID>_KEY` set.
//! - The Meeting Hub bearer goes into [`MeetingHub`], never into an environment.
//!
//! The environment is a value: what this process was started with
//! ([`HostEnv`]) and the changes on top, which [`VaultEnv::apply_to`] gives to a child. Nothing changes the
//! environment of the running process.
//!
//! What the process was started with stays, unless the vault has a value for the same name. A provider's
//! variable of that kind is trusted only while the provider keeps the vault entry and host it had when the
//! vault was first applied (ADR-0832). Only names are ever printed.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use lucid_models::local_providers::{LocalProviderDef, base_url_origin, provider_env_var};
use lucid_models::local_providers_runtime::materialize_local_providers;
use lucid_vault::cred_env::{
    CredSource, CredSourceError, EmbeddingsAuth, GitHost, creator_target_env_name, cred_env_plan,
    is_git_host_env_name,
};
use lucid_vault::engine_vault::VaultEntries;
use lucid_vault::meetings_hub::MeetingHub;
use lucid_vault::secret_fallback::HostEnv;
use lucid_vault::vault_store::VaultStore;

/// The settings that decide which credentials go where. None of them is a secret.
#[derive(Debug, Clone, Default)]
#[expect(clippy::exhaustive_structs, reason = "the caller builds it")]
pub struct EnvSettings {
    /// Embeddings are on.
    pub embeddings_enabled: bool,
    /// Their auth kind.
    pub embeddings_auth_kind: String,
    /// The vault entry of their key.
    pub embeddings_vault_ref: Option<String>,
    /// The vault entries of the Creator endpoints and remote targets.
    pub creator_vault_refs: Vec<String>,
    /// The Local Providers.
    pub local_providers: Vec<LocalProviderDef>,
}

/// What [`VaultEnv::refresh`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct VaultEnvReport {
    /// Names now set from the vault, sorted.
    pub names: Vec<String>,
    /// The Meeting Hub bearer came from the vault.
    pub meeting_hub: bool,
    /// Local Providers routed by the `models.yml` written now.
    pub local_providers: Vec<String>,
    /// The vault cannot be read: nothing was changed.
    pub problem: Option<String>,
}

/// Which vault entry a provider reads its key from, and for which host.
type Binding = (Option<String>, Option<String>);

fn binding(def: &LocalProviderDef) -> Binding {
    (def.vault_ref.clone(), base_url_origin(&def.base_url))
}

fn provider_env(def: &LocalProviderDef) -> String {
    provider_env_var(&def.omp_provider, &def.id)
}

#[derive(Default)]
struct State {
    /// Changes on top of what the process was started with; `None` removes a name.
    changes: BTreeMap<String, Option<String>>,
    /// What the last refresh set, so that the next one removes only that.
    applied: BTreeMap<String, String>,
    /// The binding each provider had at the first refresh.
    first: Option<HashMap<String, Binding>>,
    /// The bearer last taken from the vault; `None` before the first refresh that could read it.
    hub: Option<String>,
}

/// The engine's environment for the programs it starts. Methods block, as those of the vault do.
pub struct VaultEnv {
    store: Arc<VaultStore>,
    hub: Arc<MeetingHub>,
    host: HostEnv,
    models_yaml: PathBuf,
    settings: Box<dyn Fn() -> EnvSettings + Send + Sync>,
    state: Mutex<State>,
}

impl fmt::Debug for VaultEnv {
    /// Names only.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultEnv")
            .field("changes", &self.state().changes.keys().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

struct Secrets<'a>(&'a VaultEntries);

impl Secrets<'_> {
    fn get(&self, reference: &str) -> Option<String> {
        let entry = self.0.get(reference)?;
        Some(entry.value.expose().to_owned())
    }
}

impl CredSource for Secrets<'_> {
    fn refs(&self) -> Result<Vec<String>, CredSourceError> {
        Ok(self.0.keys().cloned().collect())
    }
    fn read(&self, reference: &str) -> Result<Option<String>, CredSourceError> {
        Ok(self.get(reference))
    }
    fn git_host(&self, reference: &str) -> GitHost {
        let meta = self.0.get(reference).map(|e| &e.meta);
        GitHost {
            host: meta.and_then(|m| m.host.clone()),
            label: meta.map(|m| m.label.clone()),
        }
    }
}

/// The git token variables of `entries` (`applyVaultEnv` on the clone tokens), without the meeting hub.
pub fn stored_token_env(entries: &VaultEntries) -> BTreeMap<String, String> {
    cred_env_plan(&Secrets(entries), None)
        .iter()
        .filter(|(name, _)| name.starts_with("LUCID_GIT_"))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

impl VaultEnv {
    /// `host` is what the process was started with, `models_yaml` omp's provider file, and `settings` reads
    /// the settings of the moment. Nothing is applied before the first [`VaultEnv::refresh`].
    pub fn new(
        store: Arc<VaultStore>,
        hub: Arc<MeetingHub>,
        host: HostEnv,
        models_yaml: PathBuf,
        settings: impl Fn() -> EnvSettings + Send + Sync + 'static,
    ) -> VaultEnv {
        VaultEnv {
            store,
            hub,
            host,
            models_yaml,
            settings: Box::new(settings),
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn value<'a>(&'a self, state: &'a State, name: &str) -> Option<&'a str> {
        let value = match state.changes.get(name) {
            Some(change) => change.as_deref(),
            None if self.host.platform == "win32" => {
                lucid_base::exe_path::env_value(&self.host.env, name)
            }
            None => self.host.env.get(name).map(String::as_str),
        };
        value.filter(|v| !v.is_empty())
    }

    /// The value a program started now gets for `name`; an empty one counts as none.
    pub fn get(&self, name: &str) -> Option<String> {
        self.value(&self.state(), name).map(str::to_owned)
    }

    /// Sets one variable for the programs started from now on: a provider key, as saved in Settings.
    pub fn set(&self, name: &str, value: &str) {
        let mut state = self.state();
        state
            .changes
            .insert(name.to_owned(), Some(value.to_owned()));
    }

    /// Gives `command`, which inherits this process's environment, the changes.
    pub fn apply_to(&self, command: &mut Command) {
        for (name, value) in &self.state().changes {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
    }

    /// Resolves the credentials again: at start, before any program is started, and after every write to the
    /// vault. A vault that cannot be read changes nothing.
    pub fn refresh(&self) -> VaultEnvReport {
        // Held over the whole step: two refreshes at once would each undo a part of the other.
        let mut state = self.state();
        let state = &mut *state;
        let settings = (self.settings)();
        let defs = &settings.local_providers;
        let first = state
            .first
            .get_or_insert_with(|| defs.iter().map(|d| (provider_env(d), binding(d))).collect())
            .clone();
        let vault = self.store.vault().read();
        if let Some(problem) = vault.problem {
            return VaultEnvReport {
                problem: Some(problem),
                ..VaultEnvReport::default()
            };
        }
        let secrets = Secrets(&vault.entries);
        let embeddings = EmbeddingsAuth {
            enabled: settings.embeddings_enabled,
            auth_kind: &settings.embeddings_auth_kind,
            vault_ref: settings.embeddings_vault_ref.as_deref(),
        };
        let mut plan = cred_env_plan(&secrets, Some(&embeddings));
        let hub = plan.take_meeting_hub().unwrap_or_default();
        self.hold_hub(state.hub.replace(hub.clone()).as_deref(), &hub);

        let mut env = plan.into_map();
        for reference in &settings.creator_vault_refs {
            if let Some(value) = secrets.get(reference).filter(|v| !v.is_empty()) {
                env.insert(creator_target_env_name(reference), value);
            }
        }
        let mut local_providers = Vec::new();
        if !defs.is_empty() {
            // A key the process was started with, for as long as the vault has none.
            let started_with = |reference: &str| {
                defs.iter()
                    .filter(|d| d.vault_ref.as_deref() == Some(reference))
                    .find_map(|d| {
                        let name = provider_env(d);
                        let value = self.value(state, &name)?;
                        // One this module set is no second source.
                        let ours = state.applied.get(&name).is_some_and(|a| a == value);
                        let same = first.get(&name) == Some(&binding(d));
                        (!ours && same).then(|| (name, value.to_owned()))
                    })
            };
            let mut there_already = BTreeSet::new();
            let done = materialize_local_providers(
                defs,
                |reference| {
                    secrets.get(reference).or_else(|| {
                        let (name, value) = started_with(reference)?;
                        there_already.insert(name);
                        Some(value)
                    })
                },
                &self.models_yaml,
            );
            // Such a key is not the vault's: it stays what it was, and is still there at the next refresh.
            let from_vault = done.child_env.into_iter();
            env.extend(from_vault.filter(|(name, _)| !there_already.contains(name)));
            local_providers = done.included;
            // A provider that moved starts without the key it had before.
            for d in defs {
                let name = provider_env(d);
                if !env.contains_key(&name) && first.get(&name) != Some(&binding(d)) {
                    state.changes.insert(name, None);
                }
            }
        }
        for (name, value) in std::mem::take(&mut state.applied) {
            if !env.contains_key(&name) && self.value(state, &name) == Some(&*value) {
                state.changes.insert(name, None);
            }
        }
        for (name, value) in &env {
            state.changes.insert(name.clone(), Some(value.clone()));
        }
        let names = env.keys().cloned().collect();
        state.applied = env;
        VaultEnvReport {
            names,
            meeting_hub: !hub.is_empty(),
            local_providers,
            problem: None,
        }
    }

    /// Takes the vault's bearer, `now`, over the held one. `before` is what the vault had at the last refresh,
    /// `None` at the first: then the held one can only be what the process was started with, and the vault's
    /// replaces it. Later a held one that never was in the vault is a pairing not stored yet, and stays.
    fn hold_hub(&self, before: Option<&str>, now: &str) {
        let held = self.hub.token();
        let from_vault = before.is_some_and(|b| b == held);
        if now.is_empty() {
            // Deleted from the vault.
            if from_vault && !held.is_empty() {
                self.hub.set_token("");
            }
        } else if now != held && (before.is_none() || held.is_empty() || from_vault) {
            self.hub.set_token(now);
        }
    }

    /// `LUCID_VAULT_REDACT_NAMES` for a child started with the workspace secrets `overlay` on top: every name
    /// whose value in the child comes from the vault. omp's extension replaces those values in tool results.
    pub fn redact_names<'a>(&self, overlay: impl IntoIterator<Item = &'a str>) -> String {
        let vault = self.store.vault().read();
        let state = self.state();
        let mut names: BTreeSet<&str> = overlay.into_iter().collect();
        let applied = state.applied.keys().map(String::as_str);
        names.extend(applied.filter(|n| !is_git_host_env_name(n)));
        for (reference, entry) in vault.entries.iter() {
            if let Some(name) = reference.strip_prefix("key:").filter(|n| !n.is_empty())
                && self.value(&state, name) == Some(entry.value.expose())
            {
                names.insert(name);
            }
        }
        names.into_iter().collect::<Vec<_>>().join(",")
    }
}
