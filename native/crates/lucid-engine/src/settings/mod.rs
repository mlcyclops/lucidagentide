// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `settings` of the owner table, answered by this program: the settings of `lucid-gui.json` that have
//! routes of their own, as `desktop/dev.ts` answers them. The file is written by [`Owner`] alone, and its secrets lie
//! in the engine's vault.
//!
//! Every route takes the UI token in its header only. An answer is what the TypeScript engine gives, but for a setting
//! that could not be saved: that says so, where the original says "internal error".

mod agent;
mod chat_background;
#[cfg(all(test, unix))]
mod differential;
mod gateway;
mod host_name;
pub(crate) use host_name::host_name;
mod judgment;
mod manager_question;
mod model_choice;
mod policy;
mod profile;
mod providers;
mod servers;
mod sign_in;
#[cfg(all(test, unix))]
mod tests;
mod vault;
mod vault_files;
mod voice;
mod voice_endpoint;

use std::collections::HashMap;
use std::fmt;
use std::fs::OpenOptions;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use hyper::StatusCode;
use hyper::body::Bytes;
use lucid_base::origin_guard::token_valid;
use lucid_features::settings_vault::SettingsVault;
use lucid_features::vault_destinations::{AddonConnector, Destinations};
use lucid_features::vault_env::{EnvSettings, VaultEnv};
use lucid_features::vault_env_import::{EnvFiles, MATERIALIZED_FILE};
use lucid_features::vault_lifecycle::{CleanupReport, shutdown_cleanup, startup_cleanup};
use lucid_policy::managed_config::{
    LoadedPolicy, PolicySources, load_policy, managed_asksage_only,
};
use lucid_session::util::truthy;
use lucid_settings::change::{Change, Object};
use lucid_settings::clock::SystemClock;
use lucid_settings::owner::{self, FollowUp, Owner};
use lucid_settings::registry::Effect;
use lucid_settings::settings::SaveError;
use lucid_settings::{FileError, lock_file};
use lucid_vault::engine_vault::EngineVault;
use lucid_vault::meetings_hub::{
    HubRequest, HubResponse, HubTransport, HubTransportError, MeetingHub,
};
use lucid_vault::secret_fallback::HostEnv;
use lucid_vault::vault_store::VaultStore;
use serde_json::{Value, json};
use tokio::runtime::Handle;

use crate::engine::TOKENS;
use crate::internal::InternalCalls;
use crate::log::log;
use crate::usage::{git_exe, js};
use crate::workspace::Workspace;
use agent::{Agent, Internal, Reminder};
pub use model_choice::ModelChoice;
pub(crate) use sign_in::{Plan as SignInPlan, Seen as SignInSeen};
pub use sign_in::{ProviderSignIns, SignIn};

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
    /// The settings file of an older LUCID, to start from when there is none yet.
    pub before: Option<PathBuf>,
    /// The engine's vault, which the TypeScript engine writes too.
    pub vault: EngineVault,
    /// The environment the TypeScript engine gets, with the credentials of its start line.
    pub env: HashMap<String, String>,
    /// The current workspace.
    pub workspace: Workspace,
    /// Where the organization's policy may come from.
    pub policy: PolicySources,
    /// The UI token of this start.
    pub ui_token: String,
    /// The token for settings changes between programs.
    pub settings_token: String,
    /// The key of what the program that started this one asks of the vault; empty for none.
    pub vault_token: String,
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

/// The group's state.
pub struct SettingsGroup {
    home: PathBuf,
    file: PathBuf,
    before: Option<PathBuf>,
    vault: Arc<VaultStore>,
    env: HashMap<String, String>,
    policy: PolicySources,
    ui_token: String,
    settings_token: String,
    vault_token: String,
    workspace: Workspace,
    agent: Arc<dyn Agent>,
    /// Opened at the first request, which is when this program is the file's one writer: opening it repairs a damaged
    /// file.
    opened: Mutex<Option<Arc<Opened>>>,
    /// See [`Self::oauth_memory`].
    oauth_memory: Mutex<()>,
}

/// What works on the open settings.
struct Opened {
    owner: Arc<Owner>,
    /// The `.env` files that were filled for some minutes.
    files: EnvFiles,
    /// The organization's own stores, which get a copy of a new secret.
    destinations: Destinations,
}

/// Nothing here talks to a Meeting Hub.
struct NoHub;

impl HubTransport for NoHub {
    fn send(&self, _: &HubRequest) -> Result<HubResponse, HubTransportError> {
        Err(HubTransportError)
    }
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
    /// As `Json`, with any status and what proves who answers.
    Vault(StatusCode, Vec<u8>, Option<String>),
}

/// Beside `data` in the answer to a change; both windows show it.
const SAVED_NOTE: &str = "The agent that is running does not answer and still works with the old settings. It gets the new ones as soon as it answers again.";

impl Answer {
    /// Says that the running agent does not have the change yet. An answer that says no, or that is signed, stays.
    fn with_note(mut self) -> Self {
        if let Self::Json(body) | Self::Vault(_, body, None) = &mut self
            && let Ok(Value::Object(mut answer)) = serde_json::from_slice(body)
            && answer.get("ok") == Some(&Value::Bool(true))
        {
            answer.insert("savedNote".to_owned(), SAVED_NOTE.into());
            *body = js::stringify(&answer.into());
        }
        self
    }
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
    /// Another answer than the route's own.
    Refused(Answer),
}

impl From<Answer> for Stop {
    fn from(answer: Answer) -> Self {
        Self::Refused(answer)
    }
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
            Self::Unusable | Self::Refused(_) => "internal error",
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
        if let Self::Refused(answer) = self {
            return answer;
        }
        refused(self.text())
    }
}

pub(crate) type Routed = Result<Answer, Stop>;

/// A route of the group.
pub(crate) type Route = fn(&SettingsGroup, &Asked<'_>) -> Routed;

/// What a route gets of the request.
#[derive(Clone, Copy)]
pub(crate) struct Asked<'a> {
    pub(crate) method: &'a str,
    pub(crate) path: &'a str,
    /// `x-lucid-vault-nonce` and `x-lucid-vault-auth`.
    pub(crate) vault_nonce: Option<&'a str>,
    pub(crate) vault_auth: Option<&'a str>,
    pub(crate) body: &'a [u8],
}

impl Asked<'_> {
    fn post(&self) -> bool {
        self.method == "POST"
    }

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

/// The work after a change that another program sent. The one that sends is the TypeScript engine behind this program,
/// whose routes do that work themselves.
struct NoFollowUp;

impl FollowUp for NoFollowUp {
    fn run(&self, _effect: Effect, _changes: &[Change]) -> Result<(), String> {
        Ok(())
    }
}

/// The entries that variables are made of. Not those of the local models: their file is the TypeScript engine's.
fn env_settings(owner: &Owner) -> EnvSettings {
    let mut out = EnvSettings::default();
    let Ok(settings) = owner.load() else {
        return out;
    };
    let values = settings.values;
    if let Some(embeddings) = values.get("embeddings") {
        out.embeddings_enabled = embeddings.get("enabled").is_some_and(truthy);
        text(embeddings, "authKind")
            .unwrap_or_default()
            .clone_into(&mut out.embeddings_auth_kind);
        out.embeddings_vault_ref = text(embeddings, "vaultRef").map(str::to_owned);
    }
    let made = ["creatorEndpoints", "creatorTargets"];
    let made = made.iter().flat_map(|key| list(&values, key));
    out.creator_vault_refs = made
        .filter_map(|entry| text(entry, "vaultRef").map(str::to_owned))
        .collect();
    out
}

/// Copies `from` to `to`, for its user alone. `false` when something is there, which then stays.
fn copy_new(from: &Path, to: &Path) -> io::Result<bool> {
    let bytes = std::fs::read(from)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = match options.open(to) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
        file => file?,
    };
    let written = file.write_all(&bytes).and_then(|()| file.sync_all());
    if let Err(e) = written {
        drop(file);
        let _ = std::fs::remove_file(to);
        return Err(e);
    }
    Ok(true)
}

/// `migrateLegacySettings()`: copies the settings file of an older LUCID and its `.bak` to `file` when nothing is there
/// yet. The old ones stay, and so does a file that another program puts there meanwhile.
fn start_from(before: &Path, file: &Path) -> Result<(), FileError> {
    if file.try_exists()? || !before.try_exists()? {
        return Ok(());
    }
    // Nobody reads a half of it: whoever would repair that waits for the lock and then reads again.
    let _alone = lock_file(file)?;
    let bak = |file: &Path| {
        let mut name = file.as_os_str().to_owned();
        name.push(".bak");
        PathBuf::from(name)
    };
    // Its loss costs no setting. Before the file itself, which says that all of this is done.
    let _ = copy_new(&bak(before), &bak(file));
    if !copy_new(before, file)? {
        return Ok(());
    }
    log(format_args!(
        "settings: they now live in {}; {} is no longer read",
        file.display(),
        before.display()
    ));
    Ok(())
}

impl SettingsGroup {
    /// The group on the files that `config` names, with `calls` as the way to the TypeScript engine. Reads nothing yet.
    pub fn new(config: Config, calls: InternalCalls) -> Self {
        let calls = Internal(calls, Handle::current());
        Self::with_agent(config, Arc::new(Reminder::new(calls)))
    }

    pub(crate) fn with_agent(config: Config, agent: Arc<dyn Agent>) -> Self {
        let Config {
            home,
            settings,
            before,
            vault,
            mut env,
            policy,
            workspace,
            ui_token,
            settings_token,
            vault_token,
        } = config;
        for token in TOKENS {
            env.retain(|name, _| !name.eq_ignore_ascii_case(token));
        }
        Self {
            home,
            file: settings,
            before,
            vault: Arc::new(VaultStore::new(vault)),
            env,
            policy,
            ui_token,
            settings_token,
            vault_token,
            workspace,
            agent,
            opened: Mutex::default(),
            oauth_memory: Mutex::default(),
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
            (_, "/api/asksage") => gateway::asksage,
            (_, "/api/embeddings-config") => gateway::embeddings,
            (_, "/api/ratelimits") => gateway::rate_limits,
            (_, "/api/voice-settings") => voice::settings,
            (_, "/api/voice/endpoints") => voice::endpoints,
            ("POST", "/api/voice/endpoints/import") => voice::import,
            ("POST", "/api/voice/endpoints/activate") => voice::activate,
            ("POST", "/api/voice/endpoints/remove") => voice::remove,
            // The group `sign-in`, which [`SignIn`] asks for.
            (_, "/api/accounts") => sign_in::accounts,
            ("POST", "/api/accounts/add") => sign_in::add,
            ("POST", "/api/accounts/after-limit") => sign_in::after_limit,
            ("POST", "/api/accounts/remove") => sign_in::remove,
            ("POST", "/api/accounts/switch") => sign_in::switch,
            ("POST", "/api/accounts/rename") => sign_in::rename,
            ("POST", "/api/auth/key") => sign_in::key,
            ("POST", "/api/auth/logout-all") => sign_in::logout_all,
            ("POST", "/api/auth/relogin-restored") => sign_in::relogin_restored,
            (_, "/api/judgment") => judgment::judgment,
            (_, "/api/secret/manager") => manager_question::manager,
            ("POST", "/api/judgment/bans/reset") => judgment::reset_bans,
            (_, "/api/per-call-model") => judgment::per_call_model,
            (_, "/api/vault/list") => vault::all,
            (_, "/api/vault/put") => vault::put,
            (_, "/api/vault/rotate") => vault::rotate,
            (_, "/api/vault/delete") => vault::delete,
            (_, "/api/vault/backup") => vault::backup,
            (_, "/api/vault/restore") => vault::restore,
            (
                _,
                "/api/vault/main/status"
                | "/api/vault/main/list"
                | "/api/vault/main/store"
                | "/api/vault/main/rotate"
                | "/api/vault/main/delete"
                | "/api/vault/main/import"
                | "/api/vault/main/shutdown",
            ) => vault::main_only,
            (
                _,
                "/api/vault/env/scan"
                | "/api/vault/env/import"
                | "/api/vault/env/materialize"
                | "/api/vault/env/unmaterialize",
            ) => vault_files::env,
            (
                _,
                "/api/vault/destinations"
                | "/api/vault/destinations/save"
                | "/api/vault/destinations/remove"
                | "/api/vault/destinations/auto-backup"
                | "/api/vault/destinations/check"
                | "/api/vault/destinations/list"
                | "/api/vault/push"
                | "/api/vault/pull",
            ) => vault_files::destinations,
            _ => return None,
        })
    }

    /// Whether `token`, the request's `x-lucid-token`, opens the group's routes.
    pub(crate) fn opens(&self, token: Option<&str>) -> bool {
        token_valid(token, &self.ui_token)
    }

    /// The answer of `route` to a request with this method and body. Blocks: call it on a thread of the runtime that
    /// may.
    pub(crate) fn answer(&self, route: Route, asked: &Asked<'_>) -> Answer {
        let answer = route(self, asked).unwrap_or_else(Stop::answer);
        if asked.post() && self.agent.is_behind() {
            answer.with_note()
        } else {
            answer
        }
    }

    /// The status and body for another group of this program that asks as the app does; `None` for a route the group
    /// does not have. Blocks.
    pub(crate) fn answer_inside(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
    ) -> Option<(StatusCode, Bytes)> {
        let asked = Asked {
            method,
            path,
            vault_nonce: None,
            vault_auth: None,
            body,
        };
        Some(match self.answer(Self::route(method, path)?, &asked) {
            Answer::Json(body) => (StatusCode::OK, body.into()),
            Answer::Status(status, body) => (status, body.into()),
            Answer::Vault(status, body, _) => (status, body.into()),
        })
    }

    /// The vault with the secrets. This program opens it once: each opening asks the key store, and whoever stores a
    /// secret in it has that copied to the organization's stores.
    pub fn vault(&self) -> Arc<VaultStore> {
        Arc::clone(&self.vault)
    }

    fn opened(&self) -> Result<Arc<Opened>, FileError> {
        let mut slot = self.opened.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(opened) = &*slot {
            return Ok(Arc::clone(opened));
        }
        if let Some(before) = &self.before {
            start_from(before, &self.file)?;
        }
        let owner = Arc::new(Owner::open(
            self.file.clone(),
            self.settings_token.clone(),
            Arc::new(SystemClock::default()),
            Arc::new(SettingsVault::new(Arc::clone(&self.vault))),
            Box::new(NoFollowUp),
            Arc::new(|line: &str| log(format_args!("settings: {line}"))),
        )?);
        let host = self.host();
        let data = self.env("LUCID_DATA_ROOT").map(PathBuf::from);
        let data = data.unwrap_or_else(|| self.home.join(".omp"));
        let settings = Arc::clone(&owner);
        let env = Arc::new(VaultEnv::new(
            Arc::clone(&self.vault),
            Arc::new(MeetingHub::new(Arc::new(NoHub), host.clone(), "")),
            host.clone(),
            // Never written: that is the TypeScript engine's, which hears of every change.
            PathBuf::new(),
            move || env_settings(&settings),
        ));
        env.refresh();
        let named = Arc::<Owner>::clone(&owner);
        let opened = Arc::new(Opened {
            files: EnvFiles::new(
                Arc::clone(&self.vault),
                Arc::clone(&env),
                host.clone(),
                git_exe::find(&self.env).map(PathBuf::from),
                data.join(MATERIALIZED_FILE),
            ),
            destinations: Destinations::new(
                Arc::clone(&self.vault),
                env,
                named,
                Arc::new(AddonConnector),
                host,
            ),
            owner,
        });
        // What this program or an engine before it left when it was killed.
        let left = startup_cleanup(&opened.files, self.host());
        if left != CleanupReport::default() {
            log(format_args!(
                "settings: cleaned up after an earlier run: {left:?}"
            ));
        }
        *slot = Some(Arc::clone(&opened));
        Ok(opened)
    }

    /// Takes the file over, so that it is in order for who reads it next.
    pub(crate) fn open(&self) {
        if let Err(e) = self.opened() {
            log(format_args!("settings: {e}"));
        }
    }

    /// Whether `token` is the one for changes from other programs.
    pub(crate) fn takes(&self, token: Option<&str>) -> bool {
        token_valid(token, &self.settings_token)
    }

    /// The answer to another program that wants settings changed. Blocks.
    pub(crate) fn sent(&self, request: &owner::Request<'_>) -> Option<owner::Response> {
        let owner = self
            .owner()
            .inspect_err(|e| log(format_args!("settings: {e}")));
        Some(owner.ok()?.handle(request))
    }

    /// All of the settings as they are now, with their secrets, for another group of this program. Blocks.
    pub(crate) fn stored(&self) -> Result<Object, FileError> {
        Ok(self.owner()?.load()?.values)
    }

    /// A change that another group of this program makes, of settings that nothing has to follow. Blocks.
    pub(crate) fn change(&self, edit: impl FnOnce(&mut Object)) -> Result<(), SaveError> {
        self.owner()?.update(|settings| edit(&mut settings.values))
    }

    fn owner(&self) -> Result<Arc<Owner>, FileError> {
        Ok(Arc::clone(&self.opened()?.owner))
    }

    /// Before a secret is stored: from here on the organization's stores get their copy. The secret is stored also when
    /// the settings, which name those, cannot be read.
    fn listen(&self) {
        if let Err(e) = self.opened() {
            log(format_args!(
                "settings: no store gets a copy of a new secret: {e}"
            ));
        }
    }

    /// Takes away the secrets that this program wrote in plain text for a while. For its end.
    pub fn clean_up(&self) -> CleanupReport {
        let opened = self.opened.lock().unwrap_or_else(PoisonError::into_inner);
        let opened = opened.clone();
        opened.map_or_else(CleanupReport::default, |opened| {
            shutdown_cleanup(&opened.files, self.host())
        })
    }

    fn host(&self) -> HostEnv {
        HostEnv {
            env: self.env.clone(),
            ..HostEnv::current()
        }
    }

    /// The settings with their secrets.
    /// Held from reading the sign-ins and `oauthMemory` to writing the memory, by every request that does either, so
    /// that what one has just forgotten is not remembered again by another. Taken before the settings are read.
    fn oauth_memory(&self) -> std::sync::MutexGuard<'_, ()> {
        self.oauth_memory
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn values(&self) -> Result<Object, Stop> {
        Ok(self.stored()?)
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
