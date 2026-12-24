// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which stored credential becomes which engine env var (port of `cred_env.ts`, ADR-0474): one pure plan,
//! so the two sides of the vault migration cannot drift. Values pass through; nothing here logs or stores them.
//!
//! The Meeting Hub bearer is held in the engine's memory, never in its own environment ([`CredEnv::take_meeting_hub`]).

use std::collections::BTreeMap;
use std::fmt;

use lucid_base::git_url::{
    GIT_CRED_LEGACY_REF, GIT_CRED_PREFIX, git_env_name_from_ref, git_host_slug,
    git_label_host_env_name, git_saved_host_env_name, host_from_label,
};

use crate::meetings_hub::{MEETING_HUB_CRED_REF, MEETING_HUB_TOKEN_ENV};

/// The Figma personal access token's ref.
pub const FIGMA_PAT_REF: &str = "figma_pat";
/// The env var the Meeting Hub bearer is injected as.
pub const MEETING_HUB_ENV: &str = MEETING_HUB_TOKEN_ENV;

/// A credential store could not answer. Carries no detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "a unit error implementors construct"
)]
pub struct CredSourceError;

impl fmt::Display for CredSourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("credential-unavailable")
    }
}

impl std::error::Error for CredSourceError {}

/// What an entry says about the host of a git token. No secret.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "implementors build it")]
pub struct GitHost {
    /// The host, and port, the token was saved for.
    pub host: Option<String>,
    /// The entry's label; an older one names the host only here.
    pub label: Option<String>,
}

/// The name carries a host and no secret, so it is not hidden from an agent.
pub fn is_git_host_env_name(name: &str) -> bool {
    name.starts_with("LUCID_GIT_HOST_") || name.starts_with("LUCID_GIT_LABEL_HOST_")
}

/// A credential store seen through the two operations the plan needs. An error and `None` both mean absent:
/// best effort, a launch is never blocked.
pub trait CredSource {
    /// Every stored ref.
    ///
    /// # Errors
    /// The store cannot be listed.
    fn refs(&self) -> Result<Vec<String>, CredSourceError>;
    /// The secret of one ref.
    ///
    /// # Errors
    /// The store cannot open it.
    fn read(&self, reference: &str) -> Result<Option<String>, CredSourceError>;
    /// The host a git token is for, as far as the store knows.
    fn git_host(&self, reference: &str) -> GitHost {
        let _ = reference;
        GitHost::default()
    }
}

/// The non-secret embeddings settings that decide whether its key is injected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct EmbeddingsAuth<'a> {
    /// Embeddings are on.
    pub enabled: bool,
    /// The configured auth kind; only `bearer` and `apikey` have a key to inject.
    pub auth_kind: &'a str,
    /// The key's ref.
    pub vault_ref: Option<&'a str>,
}

/// The planned variables. The values are secrets, so `Debug` prints the names only.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct CredEnv(BTreeMap<String, String>);

impl CredEnv {
    /// The value planned for a variable.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    /// Name and value pairs, by name.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// Takes the Meeting Hub bearer out of the plan. The engine keeps it in memory; a plan it applies to
    /// itself, or hands to a child of its own (omp, fleet lanes, the scanner), must not carry it.
    pub fn take_meeting_hub(&mut self) -> Option<String> {
        self.0.remove(MEETING_HUB_ENV)
    }

    /// The whole map, the Meeting Hub bearer included. Only the engine process may be started with it (it
    /// removes the bearer first thing, [`crate::meetings_hub::take_env_token`]); for anything else call
    /// [`CredEnv::take_meeting_hub`] first.
    pub fn into_map(self) -> BTreeMap<String, String> {
        self.0
    }
}

impl fmt::Debug for CredEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

/// The env vars the stored credentials produce.
pub fn cred_env_plan(src: &dyn CredSource, embeddings: Option<&EmbeddingsAuth<'_>>) -> CredEnv {
    let read = |r: &str| src.read(r).ok().flatten().filter(|v| !v.is_empty());
    let mut env = BTreeMap::new();
    let mut put = |name: &str, value: Option<String>| {
        if let Some(v) = value {
            env.insert(name.to_owned(), v);
        }
    };
    put("LUCID_FIGMA_TOKEN", read(FIGMA_PAT_REF));
    put("LUCID_GIT_PAT", read(GIT_CRED_LEGACY_REF));
    // A listing failure only drops the host-scoped tokens.
    for reference in src.refs().unwrap_or_default() {
        if let Some(name) = git_env_name_from_ref(&reference) {
            let token = read(&reference);
            if token.is_some() {
                let (name, host) = host_beside(src, &reference);
                put(&name, host);
            }
            put(&name, token);
        }
    }
    if let Some(e) = embeddings
        && e.enabled
        && matches!(e.auth_kind, "bearer" | "apikey")
        && let Some(r) = e.vault_ref.filter(|r| !r.is_empty())
    {
        put("LUCID_EMBEDDINGS_KEY", read(r));
    }
    put(MEETING_HUB_ENV, read(MEETING_HUB_CRED_REF));
    CredEnv(env)
}

/// The variable for the host of the token `reference`, and the host. A host of its own and one from a label
/// have different names, so that the reader knows which it has.
fn host_beside(src: &dyn CredSource, reference: &str) -> (String, Option<String>) {
    let slug = reference.strip_prefix(GIT_CRED_PREFIX).unwrap_or_default();
    let GitHost { host, label } = src.git_host(reference);
    let host = host.map(|h| h.trim().to_lowercase());
    if let Some(host) = host.filter(|h| !h.is_empty()) {
        return (git_saved_host_env_name(slug), Some(host));
    }
    // Only a host that this entry's ref stands for counts.
    let named = label.and_then(|l| host_from_label(&l));
    let named = named.filter(|h| git_host_slug(h) == slug);
    (git_label_host_env_name(slug), named)
}

/// The env var a Creator endpoint or remote target credential is read from:
/// `vaultRef.toUpperCase().replace(/[^A-Z0-9_]/g, "_")`, one `_` per UTF-16 unit.
pub fn creator_target_env_name(vault_ref: &str) -> String {
    let mut name = String::from("LUCID_CREATOR_TARGET_");
    for c in vault_ref.to_uppercase().chars() {
        if c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_' {
            name.push(c);
        } else {
            name.extend(std::iter::repeat_n('_', c.len_utf16()));
        }
    }
    name
}
