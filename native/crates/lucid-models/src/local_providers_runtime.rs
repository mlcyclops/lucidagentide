// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Delivery of Local Providers to omp (port of `desktop/local_providers_runtime.ts`, ADR-0135): write
//! the enabled providers into omp's `models.yml`, return the environment the omp child needs, and
//! whitelist each endpoint.
//!
//! `models.yml` holds an env-var NAME, never a secret. The write keeps every provider LUCID did not
//! author, drops those it wrote before and no longer has, and REFUSES a file it cannot read or parse
//! rather than destroy it. The vault read is injected.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use lucid_base::json;
use lucid_policy::egress_policy::is_private_or_lan_host;
use lucid_policy::network_whitelist::{
    AuthKind, AuthRef, EntryKind, NetZone, TrustScope, WhitelistEntry, ipv4_of, match_ip,
    normalize_host, update_whitelist, upsert_entry,
};
use lucid_policy::resolved::{Resolver, look_up};
use serde_json::{Map, Value};
use tokio::task::JoinSet;

use crate::local_providers::{
    EgressKind, LocalAuthKind, LocalProviderDef, OmpConfigOverlay, Skipped, Zone, egress_proposal,
    to_omp_runtime_overlay,
};
use crate::{fsio, js};

/// `models.yml` and the id list are read, merged and written as one step, or two launches at once
/// each drop the other's result. Another process is not kept out, as in TS.
static ONE_LAUNCH: Mutex<()> = Mutex::new(());

/// Largest `models.yml` or id list read; a larger one is left alone.
const FILE_CAP: u64 = 16 * 1024 * 1024;

/// omp's custom-provider registry: `LUCID_OMP_MODELS_YAML` when set (tests), else
/// `<home>/.omp/agent/models.yml`. JSON is valid YAML, so LUCID writes JSON there.
pub fn models_yaml_path(relocated: Option<&str>, home: &Path) -> PathBuf {
    relocated.filter(|p| !p.is_empty()).map_or_else(
        || home.join(".omp").join("agent").join("models.yml"),
        PathBuf::from,
    )
}

/// The provider ids LUCID authored, kept beside `models.yml` so no marker goes into omp's own file.
fn managed_ids_path(models_yaml: &Path) -> PathBuf {
    models_yaml.with_file_name(".lucid-local-managed.json")
}

/// The merged file. `Debug` omits the text: the user's own entries in it may hold keys.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain result the caller reads")]
pub struct Merged {
    /// The new file text. It may hold the user's own keys: do not log it.
    pub content: String,
    /// The ids LUCID now manages.
    pub managed_ids: Vec<String>,
    /// How many providers that are not LUCID's were kept.
    pub preserved: usize,
}

impl fmt::Debug for Merged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Merged")
            .field("content", &"<redacted>")
            .field("managed_ids", &self.managed_ids)
            .field("preserved", &self.preserved)
            .finish()
    }
}

/// Why the existing `models.yml` must not be overwritten.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MergeError {
    /// Not JSON: hand-authored YAML, most likely.
    Unparseable,
    /// JSON, but not an object.
    NotAnObject,
    /// `providers` is present and is not an object.
    ProvidersNotAnObject,
}

impl fmt::Display for MergeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unparseable => {
                "existing ~/.omp/agent/models.yml is not LUCID-managed (unparseable as JSON); refusing to overwrite"
            }
            Self::NotAnObject => "existing models.yml is not a JSON object; refusing to overwrite",
            Self::ProvidersNotAnObject => {
                "existing models.yml has a providers value that is not an object; refusing to overwrite"
            }
        })
    }
}

impl std::error::Error for MergeError {}

/// Merge LUCID's providers into the existing file text: the previously managed ids go first (so a
/// provider removed in LUCID disappears), then the current ones are written.
///
/// # Errors
/// [`MergeError`] when the text is not empty and not a JSON object LUCID can edit.
pub fn merge_models_yaml(
    existing: &str,
    overlay: &OmpConfigOverlay,
    previously_managed: &[String],
) -> Result<Merged, MergeError> {
    let trimmed = js::trim(existing);
    let mut base = if trimmed.is_empty() {
        Map::new()
    } else {
        // Strict on purpose: a half emoji read leniently would be rewritten as U+FFFD.
        match serde_json::from_str(trimmed) {
            Ok(Value::Object(m)) => m,
            Ok(_) => return Err(MergeError::NotAnObject),
            Err(_) => return Err(MergeError::Unparseable),
        }
    };
    let mut providers = match base.get_mut("providers") {
        Some(Value::Object(m)) => std::mem::take(m),
        None | Some(Value::Null | Value::Bool(_) | Value::Number(_)) => Map::new(),
        Some(Value::String(_) | Value::Array(_)) => return Err(MergeError::ProvidersNotAnObject),
    };
    for id in previously_managed {
        providers.shift_remove(id);
    }
    let preserved = providers.len();
    for (id, entry) in &overlay.providers {
        providers.insert(id.clone(), entry.to_json());
    }
    base.insert("providers".into(), Value::Object(providers));
    Ok(Merged {
        content: format!("{:#}", Value::Object(base)),
        managed_ids: overlay.providers.keys().cloned().collect(),
        preserved,
    })
}

/// The file's text, "" when there is none. Any other failure is an error: an unreadable file is not
/// an empty one.
fn read_existing(path: &Path) -> io::Result<String> {
    match fsio::open_regular(path) {
        Ok((file, _)) => String::from_utf8(fsio::read_bytes(file, FILE_CAP)?)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not UTF-8 text")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    }
}

fn read_managed_ids(path: &Path) -> Vec<String> {
    let text = fsio::read_text(path, FILE_CAP).unwrap_or_default();
    match json::parse(&text) {
        Ok(Value::Array(a)) => a
            .into_iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Replace a state file, mode 0600, following a symlink to its target (dotfile setups).
fn write_state(path: &Path, content: &str) -> io::Result<()> {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    fsio::replace_file(&target, content.as_bytes(), |_| Ok(()))
}

/// What [`materialize_local_providers`] did. `Debug` prints the env var names only.
#[derive(Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain result the caller reads")]
pub struct MaterializeResult {
    /// Env vars (name to secret) for the omp CHILD only, never LUCID's own environment.
    pub child_env: BTreeMap<String, String>,
    /// Included omp ids.
    pub included: Vec<String>,
    /// Providers left out, with the reason.
    pub skipped: Vec<Skipped>,
    /// Whether `models.yml` and the id list were written.
    pub wrote: bool,
    /// Why they were not.
    pub write_reason: Option<String>,
}

impl fmt::Debug for MaterializeResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MaterializeResult")
            .field("child_env", &self.child_env.keys().collect::<Vec<_>>())
            .field("included", &self.included)
            .field("skipped", &self.skipped)
            .field("wrote", &self.wrote)
            .field("write_reason", &self.write_reason)
            .finish()
    }
}

/// Resolve secrets through `read_secret` (None: no such secret, so an authenticated provider is
/// skipped), merge `models.yml`, and return the env the omp child needs. A vault miss or a foreign
/// or unwritable file degrades that provider or the write, never the launch.
pub fn materialize_local_providers(
    defs: &[LocalProviderDef],
    mut read_secret: impl FnMut(&str) -> Option<String>,
    models_yaml: &Path,
) -> MaterializeResult {
    let mut secrets = BTreeMap::new();
    for def in defs {
        let Some(vault_ref) = def.vault_ref.as_deref().filter(|r| !r.is_empty()) else {
            continue;
        };
        if def.enabled
            && def.auth_kind != LocalAuthKind::None
            && !secrets.contains_key(vault_ref)
            && let Some(secret) = read_secret(vault_ref).filter(|s| !s.is_empty())
        {
            secrets.insert(vault_ref.to_owned(), secret);
        }
    }
    let available: BTreeSet<String> = secrets.keys().cloned().collect();
    let runtime = to_omp_runtime_overlay(defs, &available);
    let _one = ONE_LAUNCH.lock().unwrap_or_else(PoisonError::into_inner);
    let managed_path = managed_ids_path(models_yaml);
    let managed = read_managed_ids(&managed_path);
    if defs.is_empty() && managed.is_empty() {
        return MaterializeResult::default();
    }
    let written = read_existing(models_yaml)
        .map_err(|e| format!("cannot read the existing models.yml ({e}); refusing to overwrite"))
        .and_then(|text| {
            merge_models_yaml(&text, &runtime.overlay, &managed).map_err(|e| e.to_string())
        })
        .and_then(|merged| {
            let ids = Value::from(merged.managed_ids).to_string();
            models_yaml
                .parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| write_state(models_yaml, &merged.content))
                .and_then(|()| write_state(&managed_path, &ids))
                .map_err(|e| e.to_string())
        });
    MaterializeResult {
        child_env: runtime
            .env
            .into_iter()
            .filter_map(|(name, vault_ref)| Some((name, secrets.get(&vault_ref)?.clone())))
            .collect(),
        included: runtime.included,
        skipped: runtime.skipped,
        wrote: written.is_ok(),
        write_reason: written.err(),
    }
}

/// The whitelist entry an enabled provider needs (stable id `lp_<id>`, the credential by vault
/// reference). None when disabled or the base URL has no host. `now` is JS epoch milliseconds.
///
/// `addresses` is where the endpoint is now ([`provider_addresses`]). The user typed the endpoint, so the entry keeps
/// the answer for the local network or for this machine when its address is there; with addresses both answers are
/// named, so a server that moved loses the mark. `None`, the name could not be looked up: the marks the entry has stay.
pub fn local_provider_egress_entry(
    def: &LocalProviderDef,
    now: f64,
    addresses: Option<&[String]>,
) -> Option<WhitelistEntry> {
    if !def.enabled {
        return None;
    }
    let proposal = egress_proposal(def)?;
    let mut entry = WhitelistEntry::new(
        &format!("lp_{}", def.id),
        match proposal.kind {
            EgressKind::Domain => EntryKind::Domain,
            EgressKind::Ip => EntryKind::Ip,
        },
        &proposal.pattern,
        match proposal.zone {
            Zone::Internal => NetZone::Internal,
            Zone::External => NetZone::External,
        },
        TrustScope::Always,
    );
    entry.added_at = Some(now);
    if let Some(addresses) = addresses {
        entry.local_address = Some(
            addresses
                .iter()
                .any(|a| is_private_or_lan_host(a) && !is_loopback(a)),
        );
        entry.loopback_address = Some(addresses.iter().any(|a| is_loopback(a)));
    }
    entry.auth = proposal
        .vault_ref
        .filter(|r| !r.is_empty())
        .map(|vault_ref| AuthRef {
            // bearer and apikey are both API-token style
            kind: if def.auth_kind == LocalAuthKind::Basic {
                AuthKind::Basic
            } else {
                AuthKind::Apikey
            },
            vault_ref,
            username: None,
            header: None,
            note: Some(format!("Local Provider · {}", def.name)),
        });
    Some(entry)
}

fn is_loopback(address: &str) -> bool {
    address == "::1" || match_ip("127.0.0.0/8", address)
}

/// The addresses a provider's endpoint is at now (the address itself when typed as one); `None` when it cannot be
/// found within the time limit of a lookup.
pub async fn provider_addresses(def: &LocalProviderDef, resolve: &Resolver) -> Option<Vec<String>> {
    let host = normalize_host(&def.base_url)?;
    if ipv4_of(&host).is_some() || host.contains(':') {
        return Some(vec![host]);
    }
    let found = look_up(resolve, &host).await.ok()?;
    Some(found.iter().map(|a| a.ip().to_string()).collect())
}

/// Upsert each enabled provider's endpoint into the whitelist at `whitelist` (idempotent), looking its name up first
/// for the local marks; returns how many. One step under the lock of the file; none when the file cannot be read whole
/// or written, and it stays as it is.
pub async fn register_local_provider_egress(
    defs: &[LocalProviderDef],
    now: f64,
    whitelist: &Path,
    resolve: &Resolver,
) -> usize {
    // The lookups run at once: one slow name does not add to another.
    let mut lookups = JoinSet::new();
    for (i, def) in defs.iter().enumerate() {
        if local_provider_egress_entry(def, now, None).is_some() {
            let (def, resolve) = (def.clone(), Arc::clone(resolve));
            lookups.spawn(async move { (i, provider_addresses(&def, &resolve).await) });
        }
    }
    let mut found = lookups.join_all().await;
    found.sort_unstable_by_key(|(i, _)| *i);
    let entries: Vec<_> = found
        .iter()
        .filter_map(|(i, addresses)| {
            local_provider_egress_entry(&defs[*i], now, addresses.as_deref())
        })
        .collect();
    let saved = !entries.is_empty()
        && update_whitelist(whitelist, |store| {
            entries.iter().fold(store, |s, e| upsert_entry(&s, e))
        });
    if saved { entries.len() } else { 0 }
}
