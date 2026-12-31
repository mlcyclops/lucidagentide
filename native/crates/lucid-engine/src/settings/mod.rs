// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `settings` of the owner table, answered by this program: the settings of `lucid-gui.json` that have
//! routes of their own, as `desktop/dev.ts` answers them. The file is written by [`Owner`] alone, and its secrets lie
//! in the engine's vault.
//!
//! Every route takes the UI token in its header only. An answer is what the TypeScript engine gives, but for a setting
//! that could not be saved: that says so, where the original says "internal error".

mod chat_background;
#[cfg(all(test, unix))]
mod differential;
mod host_name;
mod judgment;
mod policy;
mod profile;
mod providers;
mod servers;
#[cfg(all(test, unix))]
mod tests;
mod voice;
mod voice_endpoint;

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use hyper::StatusCode;
use lucid_base::origin_guard::token_valid;
use lucid_features::settings_vault::SettingsVault;
use lucid_policy::managed_config::{
    LoadedPolicy, PolicySources, load_policy, managed_asksage_only,
};
use lucid_session::util::truthy;
use lucid_settings::FileError;
use lucid_settings::change::{Change, Object};
use lucid_settings::clock::SystemClock;
use lucid_settings::owner::{FollowUp, Owner};
use lucid_settings::registry::Effect;
use lucid_settings::settings::SaveError;
use lucid_vault::engine_vault::EngineVault;
use lucid_vault::vault_store::VaultStore;
use serde_json::{Value, json};
use tokio::runtime::Handle;

use crate::internal::InternalCalls;
use crate::log::log;
use crate::usage::js;

/// What the group is given at the start.
#[expect(
    clippy::exhaustive_structs,
    reason = "built field by field by the program and its tests"
)]
pub struct Config {
    /// The user's home folder.
    pub home: PathBuf,
    /// The settings file ([`crate::workspace::settings_file`]).
    pub settings: PathBuf,
    /// The engine's vault, which the TypeScript engine writes too.
    pub vault: EngineVault,
    /// The environment the TypeScript engine gets, with the credentials of its start line.
    pub env: HashMap<String, String>,
    /// Where the organization's policy may come from.
    pub policy: PolicySources,
    /// The UI token of this start.
    pub ui_token: String,
    /// The token for settings changes between programs.
    pub settings_token: String,
}

/// Without the environment and the tokens, which are secrets.
impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("home", &self.home)
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

/// What the routes ask of the TypeScript engine. Each call blocks until it is done.
pub(crate) trait Agent: Send + Sync {
    /// Restarts the agent program, so that it starts with what is stored now.
    fn restart(&self);

    /// Makes the TypeScript engine read the stored credentials again, for itself and what it starts.
    fn reload_credentials(&self);
}

impl Agent for InternalCalls {
    fn restart(&self) {
        if let Err(e) = Handle::current().block_on(self.restart_agent()) {
            log(format_args!("settings: the agent was not restarted: {e}"));
        }
    }

    fn reload_credentials(&self) {
        if let Err(e) = Handle::current().block_on(InternalCalls::reload_credentials(self)) {
            log(format_args!(
                "settings: the credentials were not read again: {e}"
            ));
        }
    }
}

/// The group's state.
pub struct SettingsGroup {
    home: PathBuf,
    file: PathBuf,
    vault: Arc<VaultStore>,
    env: HashMap<String, String>,
    policy: PolicySources,
    ui_token: String,
    settings_token: String,
    agent: Box<dyn Agent>,
    /// Opened at the first request, which is when this program is the file's one writer: opening it repairs a damaged
    /// file.
    owner: Mutex<Option<Arc<Owner>>>,
}

impl fmt::Debug for SettingsGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SettingsGroup")
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

/// An answer, by how the TypeScript engine writes it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    /// `json(..)`: status 200, not to be cached.
    Json(Vec<u8>),
    /// `Response.json(..)` with another status.
    Status(StatusCode, String),
}

/// Why a route has no answer of its own.
#[derive(Debug)]
pub(crate) enum Stop {
    /// Where the original throws: a body or a field it cannot work with.
    Unusable,
    /// The settings could not be read or written. Nothing was changed.
    Settings(SaveError),
    /// As much for a file of its own.
    File(io::Error),
}

impl From<SaveError> for Stop {
    fn from(e: SaveError) -> Self {
        Self::Settings(e)
    }
}

impl From<FileError> for Stop {
    fn from(e: FileError) -> Self {
        Self::Settings(e.into())
    }
}

impl Stop {
    /// What the user is told. The log has the rest.
    fn text(self) -> &'static str {
        match self {
            Self::Unusable => "internal error",
            Self::Settings(SaveError::Vault(e)) => {
                log(format_args!("settings: {e}"));
                "Nothing was saved: the vault that keeps your keys cannot be used. The old value is still in place."
            }
            Self::Settings(e) => {
                log(format_args!("settings: {e}"));
                "Nothing was saved: the settings file cannot be read or written. The old value is still in place."
            }
            Self::File(e) => {
                log(format_args!("settings: {e}"));
                "Nothing was saved: the file cannot be read or written. The old value is still in place."
            }
        }
    }

    fn answer(self) -> Answer {
        refused(self.text())
    }
}

pub(crate) type Routed = Result<Answer, Stop>;

/// A route of the group.
pub(crate) type Route = fn(&SettingsGroup, &Asked<'_>) -> Routed;

/// What a route gets of the request.
pub(crate) struct Asked<'a> {
    post: bool,
    body: &'a [u8],
}

impl Asked<'_> {
    /// `await req.json()` of which a route then reads members: `null` and what is no JSON cannot be read, and any
    /// other value without members has none.
    fn members(&self) -> Result<Object, Stop> {
        match serde_json::from_slice(self.body) {
            Ok(Value::Object(members)) => Ok(members),
            Ok(Value::Null) | Err(_) => Err(Stop::Unusable),
            Ok(_) => Ok(Object::new()),
        }
    }
}

fn json_answer(body: &Value) -> Answer {
    Answer::Json(js::stringify(body))
}

/// `json({ ok: true, data })`.
fn done(data: Value) -> Answer {
    let mut out = Object::new();
    out.insert("ok".to_owned(), true.into());
    out.insert("data".to_owned(), data);
    json_answer(&out.into())
}

/// `json({ ok: false, error })`.
fn refused(error: &str) -> Answer {
    json_answer(&json!({ "ok": false, "error": error }))
}

/// `values[key] ?? other`.
fn or(values: &Object, key: &str, other: Value) -> Value {
    match values.get(key) {
        None | Some(Value::Null) => other,
        Some(value) => value.clone(),
    }
}

/// `!!values[key]`.
fn on(values: &Object, key: &str) -> bool {
    values.get(key).is_some_and(truthy)
}

/// The elements of the list `values[key]`.
fn list<'a>(values: &'a Object, key: &str) -> &'a [Value] {
    values
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// `values[key]` when it is text.
fn text<'a>(values: &'a Value, key: &str) -> Option<&'a str> {
    values.get(key).and_then(Value::as_str)
}

/// The work after a change that another program sent.
struct NoFollowUp;

impl FollowUp for NoFollowUp {
    fn run(&self, _effect: Effect, _changes: &[Change]) -> Result<(), String> {
        Err("this program does not take changes from others yet".to_owned())
    }
}

impl SettingsGroup {
    /// The group on the files that `config` names, with `calls` as the way to the TypeScript engine. Reads nothing yet.
    pub fn new(config: Config, calls: InternalCalls) -> Self {
        Self::with_agent(config, Box::new(calls))
    }

    pub(crate) fn with_agent(config: Config, agent: Box<dyn Agent>) -> Self {
        let Config {
            home,
            settings,
            vault,
            env,
            policy,
            ui_token,
            settings_token,
        } = config;
        Self {
            home,
            file: settings,
            vault: Arc::new(VaultStore::new(vault)),
            env,
            policy,
            ui_token,
            settings_token,
            agent,
            owner: Mutex::default(),
        }
    }

    /// The route a request of the group asks; `None` for one the group does not have.
    pub(crate) fn route(method: &str, path: &str) -> Option<Route> {
        Some(match (method, path) {
            (_, "/api/settings") => profile::settings,
            (_, "/api/managed") => policy::managed,
            (_, "/api/china-ack") => profile::china_ack,
            (_, "/api/thirdparty-ack") => profile::thirdparty_ack,
            (_, "/api/ui/prefs") => profile::ui_prefs,
            (_, "/api/codegraph/agent") => profile::codegraph_agent,
            (_, "/api/result-window") => providers::result_window,
            (_, "/api/mcp") => servers::mcp,
            ("POST", "/api/mcp/remove") => servers::mcp_remove,
            ("POST", "/api/mcp/toggle") => servers::mcp_toggle,
            (_, "/api/agents") => servers::agents,
            ("POST", "/api/agents/remove") => servers::agents_remove,
            ("POST", "/api/agents/toggle") => servers::agents_toggle,
            (_, "/api/chat-bg") => chat_background::chat_background,
            (_, "/api/local-providers") => providers::local_providers,
            ("POST", "/api/local-providers/delete") => providers::local_providers_delete,
            ("POST", "/api/local-providers/enable") => providers::local_providers_enable,
            (_, "/api/model-endpoints") => providers::model_endpoints,
            ("POST", "/api/model-endpoints/add") => providers::model_endpoints_add,
            (_, "/api/voice-settings") => voice::settings,
            (_, "/api/voice/endpoints") => voice::endpoints,
            ("POST", "/api/voice/endpoints/import") => voice::import,
            ("POST", "/api/voice/endpoints/activate") => voice::activate,
            ("POST", "/api/voice/endpoints/remove") => voice::remove,
            (_, "/api/judgment") => judgment::judgment,
            ("POST", "/api/judgment/bans/reset") => judgment::reset_bans,
            (_, "/api/per-call-model") => judgment::per_call_model,
            _ => return None,
        })
    }

    /// Whether `token`, the request's `x-lucid-token`, opens the group's routes.
    pub(crate) fn opens(&self, token: Option<&str>) -> bool {
        token_valid(token, &self.ui_token)
    }

    /// The answer of `route` to a request with this method and body. Blocks: call it on a thread of the runtime that
    /// may.
    pub(crate) fn answer(&self, route: Route, method: &str, body: &[u8]) -> Answer {
        let asked = Asked {
            post: method == "POST",
            body,
        };
        route(self, &asked).unwrap_or_else(Stop::answer)
    }

    fn owner(&self) -> Result<Arc<Owner>, FileError> {
        let mut slot = self.owner.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(owner) = &*slot {
            return Ok(Arc::clone(owner));
        }
        let owner = Arc::new(Owner::open(
            self.file.clone(),
            self.settings_token.clone(),
            Arc::new(SystemClock::default()),
            Arc::new(SettingsVault::new(Arc::clone(&self.vault))),
            Box::new(NoFollowUp),
            Arc::new(|line: &str| log(format_args!("settings: {line}"))),
        )?);
        *slot = Some(Arc::clone(&owner));
        Ok(owner)
    }

    /// The settings with their secrets.
    fn values(&self) -> Result<Object, Stop> {
        Ok(self.owner()?.load()?.values)
    }

    /// Makes `edit` on the settings as they are in the file and writes what it changed, all of it or nothing.
    fn update<T>(&self, edit: impl FnOnce(&mut Object) -> T) -> Result<T, Stop> {
        let mut out = None;
        self.owner()?
            .update(|settings| out = Some(edit(&mut settings.values)))?;
        Ok(out.expect("a change that is saved was made"))
    }

    /// A variable of the TypeScript engine; an empty one counts as none.
    fn env(&self, name: &str) -> Option<&str> {
        self.env
            .get(name)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }

    fn policy(&self) -> LoadedPolicy {
        load_policy(&self.policy)
    }

    /// Whether the chat is held to `AskSage`, by the user or by the organization.
    fn asksage_locked(values: &Object, policy: &LoadedPolicy) -> bool {
        on(values, "asksageOnly") || managed_asksage_only(policy.policy.config())
    }
}
