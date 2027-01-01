// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One start of the main agent: `start()` of `desktop/acp_backend.ts` up to the process. Settings, keys, the policy and
//! the workspace are read again for every start.
//!
//! What omp's own SDK has to say (the skills of a workspace) and what another group still owns (the addresses of the
//! extensions, the accounts) comes from the TypeScript engine, in one call ([`InternalCalls::prepare_agent`]). When it
//! does not answer, nothing starts.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use lucid_base::build_flavor::{flavor_info, resolve_build_flavor};
use lucid_base::origin_guard::token_valid;
use lucid_base::owned_child::Breakaway;
use lucid_base::repo_root::RepoResolution;
use lucid_cli::data_root::discovery_files;
use lucid_cli::egress::AuditFile;
use lucid_cli::omp_launch::{omp_entry_of, omp_head_length};
use lucid_cli::policy::{APPENDED_POLICY, MASTER_APPENDED_POLICY};
use lucid_cli::repo::launcher_bun;
use lucid_cli::run::{self, boots_here, trusted_folders};
use lucid_cli::sandbox::daemon::Daemons;
use lucid_cli::sandbox::folders::install_folders;
use lucid_cli::sandbox::mxc;
use lucid_cli::sandbox::win_grants::{self, WindowsGrants};
use lucid_cli::sandbox::windows_host::{self, GrantsAsk};
use lucid_cli::sandbox::{
    Backend, BackendResolution, SandboxCtx, SandboxDecision, SandboxPlan, SandboxProxy,
    host_platform, live_resolution, proxy_child_env, require_isolation,
};
use lucid_cli::start_folder::start_root;
use lucid_features::vault_env::{EnvSettings, VaultEnv};
use lucid_features::vault_env_import::{EnvFiles, MATERIALIZED_FILE};
use lucid_models::acp::ContainedSpawn;
use lucid_models::local_providers::{LocalProviderDef, provider_env_var};
use lucid_models::model_roles::{HeavyRoleInput, heavy_role_model, write_model_roles_overlay};
use lucid_models::omp_start::{
    Base, Carries, Checked, ConfigOverlays, Environment, Isolation, Launch, Models, Permitted,
    Ready, Redact, Sandbox, Session, TheirRules, find_omp,
};
use lucid_models::result_window::{
    chat_model_context_window, parse_result_window_setting, resolve_result_window,
    write_result_window_overlay,
};
use lucid_models::short_answers::{Lockdown, Managed, ManagedConfig, ModelFacts, ModelRule};
use lucid_policy::egress_proxy::{Bind, audit_sink, ensure_egress_proxy};
use lucid_policy::incident_store::engine_data_root;
use lucid_policy::judgment_policy::write_judgment_overlay;
use lucid_policy::lockdown_route::{EnclaveProviderRef, enclave_host_set};
use lucid_policy::managed_config::{
    DangerKind, LoadedPolicy, PolicySources, danger_mode_allowed, load_policy, managed_asksage_only,
};
use lucid_session::util::slice_utf16;
use lucid_settings::change::Object;
use lucid_vault::engine_vault::EngineVault;
use lucid_vault::env_name_policy::may_hold_global_env;
use lucid_vault::meetings_hub::{
    HubRequest, HubResponse, HubTransport, HubTransportError, MeetingHub,
};
use lucid_vault::secret_fallback::HostEnv;
use lucid_vault::vault_store::VaultPut;
use lucid_vault::vault_store::VaultStore;
use lucid_vault::vault_types::{VaultKind, VaultSource};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tokio::runtime::Handle;

use super::grants::{self, Grants};
use super::idle::{OPEN_WORK_SPAWN, OpenWork};
use super::secrets;
use crate::engine::TOKENS;
use crate::internal::{Folders, InternalCalls, PreparedAgent};
use crate::log::log;
use crate::proof::Secret;
use crate::settings::{Answer, Asked, SettingsGroup};
use crate::workspace::Workspace;

/// Variables of this program that LUCID's extensions read. Every other `LUCID_` name stays here.
const HANDED_ON: [&str; 8] = [
    "LUCID_DATA_ROOT",
    "LUCID_RESOURCES",
    "LUCID_MANAGED_CONFIG",
    "LUCID_FIPS_REQUIRED",
    "LUCID_AGENTS_FILE",
    "LUCID_KSYNC_IDENTITY",
    "LUCID_KSYNC_JOURNAL",
    "LUCID_SCANNER_BESIDE",
];
/// The settings that go to the `AskSage` extension as variables (`envFor` of `desktop/settings_store.ts`).
const ASKSAGE: [(&str, &str); 4] = [
    ("asksageBaseUrl", "ASKSAGE_BASE_URL"),
    ("asksageDatasets", "ASKSAGE_DATASETS"),
    ("asksageQueryModel", "ASKSAGE_QUERY_MODEL"),
    ("asksagePersona", "ASKSAGE_PERSONA"),
];

/// What the starts are made from.
#[expect(
    clippy::exhaustive_structs,
    reason = "built field by field by the program and its tests"
)]
pub struct Config {
    /// The user's home folder.
    pub home: PathBuf,
    /// Where LUCID's files are.
    pub repo: RepoResolution,
    /// The environment the TypeScript engine gets, with the credentials of its start line.
    pub env: HashMap<String, String>,
    /// The current workspace.
    pub workspace: Workspace,
    /// Where the organization's policy may come from.
    pub policy: PolicySources,
    /// The port the app and the agents know.
    pub public_port: u16,
    /// omp is ended when nobody needs it for this long.
    pub idle: Duration,
}

/// The `idle` of the app, which may have told another one.
pub fn idle_time(told: Option<u32>) -> Duration {
    Duration::from_millis(u64::from(told.unwrap_or(crate::start_line::IDLE_STOP_MS)))
}

/// Without the environment, which holds secrets.
impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("home", &self.home)
            .field("repo", &self.repo.root)
            .finish_non_exhaustive()
    }
}

/// No meeting hub is asked for a start.
struct NoHub;

impl HubTransport for NoHub {
    fn send(&self, _: &HubRequest) -> Result<HubResponse, HubTransportError> {
        Err(HubTransportError)
    }
}

/// Makes the starts of the main agent.
pub struct Launcher {
    config: Config,
    settings: Arc<SettingsGroup>,
    calls: InternalCalls,
    runtime: Handle,
    /// Opens this program's routes for the agent of the chat, and for nobody else.
    agent_token: Option<Secret>,
    /// Lets the agent that was started last ask the user for a secret, and no other: not a lane.
    secret_token: Mutex<Option<Secret>>,
    /// The folders the user gives for good.
    grants: Grants,
    open_work: OpenWork,
    /// `<data root>/engine-chat`: the folder of the starts and the settings files written for them.
    folder: PathBuf,
    providers: Arc<VaultEnv>,
    secrets: EnvFiles,
    /// The workspace of the last start, and the tool servers for its session.
    last: Mutex<(PathBuf, Value)>,
    checked: Mutex<Checks>,
    /// The rules of the user and of the project that the last start set aside.
    theirs: Mutex<TheirRules>,
}

/// What the check of a container of Windows was about ([`start_facts`]).
type Facts = [u8; 32];

/// The answers of the check of a container of Windows: whether the agent starts inside, which takes seconds.
#[derive(Debug, Default)]
struct Checks {
    /// The start that was made last, until it has a session.
    last: Option<Facts>,
    /// A start that led to a session: the next one like it goes unchecked.
    good: Option<Facts>,
}

impl fmt::Debug for Launcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Launcher")
            .field("config", &self.config)
            .field("folder", &self.folder)
            .finish_non_exhaustive()
    }
}

/// The link with `token` as its `t`, when it has one.
fn with_token(link: &str, token: &str) -> String {
    let Some((base, query)) = link.split_once('?') else {
        return link.to_owned();
    };
    let part = |part: &str| match part.split_once('=') {
        Some(("t", _)) => format!("t={token}"),
        _ => part.to_owned(),
    };
    let query: Vec<String> = query.split('&').map(part).collect();
    format!("{base}?{}", query.join("&"))
}

/// Everything read for one start.
struct Now {
    values: Object,
    providers: Vec<LocalProviderDef>,
    workspace: PathBuf,
    /// The last chat model, empty when unknown.
    model: String,
}

impl Launcher {
    /// Reads nothing yet. `runtime` serves the proxy of the sandbox and the calls to the TypeScript engine; a start is
    /// made on a thread outside of it.
    pub fn new(
        mut config: Config,
        vault: EngineVault,
        settings: Arc<SettingsGroup>,
        calls: InternalCalls,
        runtime: Handle,
    ) -> Self {
        if cfg!(windows) {
            // A name counts in any case there, and this map is looked up by its exact spelling.
            let env = config.env.drain();
            config.env = env.map(|(n, v)| (n.to_ascii_uppercase(), v)).collect();
        }
        for token in TOKENS {
            config
                .env
                .retain(|name, _| !name.eq_ignore_ascii_case(token));
        }
        let root = start_root(&config.env, &config.home.to_string_lossy(), host_platform());
        let folder = Path::new(&root).join("engine-chat");
        let store = Arc::new(VaultStore::new(vault));
        let host = HostEnv {
            env: config.env.clone(),
            ..HostEnv::current()
        };
        let read = Arc::clone(&settings);
        let providers = Arc::new(VaultEnv::new(
            Arc::clone(&store),
            Arc::new(MeetingHub::new(Arc::new(NoHub), host.clone(), "")),
            host.clone(),
            // Not omp's own file, which the owner of the settings writes: only the keys are of use here.
            folder.join("models.yml"),
            move || {
                let mut out = EnvSettings::default();
                match values(&read) {
                    Ok(values) => out.local_providers = local_providers(&values),
                    Err(e) => log(format_args!("chat: {e}")),
                }
                out
            },
        ));
        let secrets = EnvFiles::new(
            store,
            Arc::clone(&providers),
            host,
            None,
            Path::new(&root).join(MATERIALIZED_FILE),
        );
        Self {
            open_work: OpenWork::new(config.idle),
            config,
            settings,
            calls,
            runtime,
            agent_token: Secret::new().ok(),
            secret_token: Mutex::default(),
            grants: Grants::default(),
            folder,
            providers,
            secrets,
            last: Mutex::new((PathBuf::new(), json!([]))),
            checked: Mutex::default(),
            theirs: Mutex::default(),
        }
    }

    /// The workspace of the last start and the `mcpServers` of a session there. The agent of that start works there,
    /// whatever was chosen since.
    pub(super) fn last(&self) -> (PathBuf, Value) {
        let last = self.last.lock();
        last.unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn checks(&self) -> MutexGuard<'_, Checks> {
        self.checked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The agent of the last start has a session.
    pub(super) fn started(&self) {
        let mut checks = self.checks();
        checks.good = checks.last;
    }

    /// The agent was given a folder: the next start is checked.
    pub(super) fn rights_changed(&self) {
        *self.checks() = Checks::default();
    }

    /// The model used last, empty when unknown: what a new lane starts on.
    pub(crate) fn last_model(&self) -> String {
        self.now().map(|now| now.model).unwrap_or_default()
    }

    /// Whether `token` is the one that the agent of the chat has.
    pub(super) fn is_agent(&self, token: &str) -> bool {
        let own = self.agent_token.as_ref();
        own.is_some_and(|own| token_valid(Some(token), own.expose()))
    }

    /// Whether `token` is the one the agent of the chat may ask for a secret with.
    pub(super) fn may_ask_for_secrets(&self, token: Option<&str>) -> bool {
        let own = self
            .secret_token
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        own.as_ref()
            .is_some_and(|own| token_valid(token, own.expose()))
    }

    /// The folder the user works in now.
    pub(super) fn workspace(&self) -> Option<PathBuf> {
        self.config.workspace.current().ok()
    }

    pub(super) fn host_env(&self) -> HostEnv {
        HostEnv {
            env: self.config.env.clone(),
            ..HostEnv::current()
        }
    }

    pub(super) fn secret_ref(
        &self,
        env: &str,
        workspace: Option<&str>,
        label: &str,
    ) -> Result<String, String> {
        self.settings.secret_ref(env, workspace, label)
    }

    pub(super) fn held_secret(&self, reference: &str) -> Option<String> {
        self.settings.held_secret(reference)
    }

    /// Puts a value that the user gave into the vault.
    pub(super) fn store_secret(
        &self,
        reference: &str,
        value: &str,
        kind: VaultKind,
        label: &str,
        workspace: Option<&str>,
        env: Option<&str>,
    ) -> Result<Value, String> {
        self.settings.store_secret(&VaultPut {
            label: Some(label),
            workspace,
            env_name: env,
            ..VaultPut::new(reference, value, kind, VaultSource::AgentRequest)
        })
    }

    /// A line of the audit: names, never values.
    pub(super) fn audit_secret(&self, decision: &'static str, reason: &str) {
        let (calls, reason) = (self.calls.clone(), slice_utf16(reason, 200).to_owned());
        self.runtime.spawn(async move {
            if let Err(e) = calls.record_secret(decision, &reason).await {
                log(format_args!(
                    "chat: a secret request is not in the audit: {e}"
                ));
            }
        });
    }

    pub(super) const fn grants(&self) -> &Grants {
        &self.grants
    }

    pub(super) fn home(&self) -> &Path {
        &self.config.home
    }

    pub(super) const fn idle(&self) -> Duration {
        self.config.idle
    }

    pub(super) const fn env(&self) -> &HashMap<String, String> {
        &self.config.env
    }

    pub(super) const fn open_work(&self) -> &OpenWork {
        &self.open_work
    }

    pub(crate) fn calls(&self) -> &InternalCalls {
        &self.calls
    }

    pub(crate) fn runtime(&self) -> &Handle {
        &self.runtime
    }

    /// A start in its sandbox. Blocks: not to be called on a thread of the runtime.
    ///
    /// # Errors
    /// Why nothing may start, for the person.
    pub fn launch(&self) -> Result<Ready, String> {
        let now = self.now()?;
        let (ready, servers) = self.start(&now, None)?;
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = (now.workspace, servers);
        Ok(ready)
    }

    /// The start of the fleet lane `lane` in `folder`, in its sandbox. Blocks, as [`Launcher::launch`] does, and
    /// leaves what that one told of the chat as it is.
    ///
    /// # Errors
    /// Why nothing may start, for the person.
    pub fn launch_lane(&self, lane: &str, folder: &Path) -> Result<Ready, String> {
        let mut now = self.now()?;
        folder.clone_into(&mut now.workspace);
        Ok(self.start(&now, Some(lane))?.0)
    }

    /// A start of the chat, or of `lane`, and the tool servers of its session.
    fn start(&self, now: &Now, lane: Option<&str>) -> Result<(Ready, Value), String> {
        let home = self.config.home.to_string_lossy();
        let workspace = text(&now.workspace)?;
        let mut resolution = live_resolution(&home, &workspace);
        if let Err(why) = &resolution {
            return Err(format!("The agent was not started: {why}"));
        }
        let prepared = self
            .runtime
            .block_on(self.calls.prepare_agent(&now.workspace))
            .map_err(|e| format!("the agent could not be prepared: {e}"))?;
        let servers = prepared.mcp_servers.clone();
        let launch = self.describe(now, lane, prepared, &resolution)?;
        let checked = launch.check().map_err(|e| e.to_string())?;
        self.theirs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone_from(checked.their_rules());
        let sandbox = if isolates(&resolution) {
            let wrapped = self.wrap(&launch, &checked, &workspace, &mut resolution)?;
            Sandbox::Wrapped {
                start: wrapped,
                carries: Carries::Arguments,
            }
        } else {
            let reason =
                resolution.map_or_else(|why| why, |r| r.disclosure(host_platform()).join(" "));
            log(format_args!("chat: {reason}"));
            Sandbox::Unavailable {
                reason,
                isolation: if require_isolation() {
                    Isolation::Required
                } else {
                    Isolation::NotRequired
                },
            }
        };
        let ready = checked.contain(sandbox).map_err(|e| e.to_string())?;
        Ok((ready, servers))
    }

    /// Whose rule would have let a call through that the card is about (`setAside`).
    pub(super) fn set_aside(&self, tool: &str, command: Option<&str>) -> Option<String> {
        let theirs = self.theirs.lock().unwrap_or_else(PoisonError::into_inner);
        theirs.set_aside(tool, command)
    }

    fn now(&self) -> Result<Now, String> {
        let values = values(&self.settings)?;
        let model = values.get("lastModel").and_then(Value::as_str);
        let workspace = self.config.workspace.current();
        Ok(Now {
            providers: local_providers(&values),
            workspace: workspace.map_err(|e| format!("the settings cannot be read: {e}"))?,
            model: model.unwrap_or_default().to_owned(),
            values,
        })
    }

    /// The `data` of a settings route, as the window gets it.
    fn view(&self, path: &str) -> Result<Value, String> {
        let asked = Asked {
            method: "GET",
            path,
            vault_nonce: None,
            vault_auth: None,
            body: b"",
        };
        let route = SettingsGroup::route("GET", path).ok_or("no such setting")?;
        let Answer::Json(body) = self.settings.answer(route, &asked) else {
            return Err(format!("{path} cannot be read"));
        };
        let mut body: Value =
            serde_json::from_slice(&body).map_err(|e| format!("{path} cannot be read: {e}"))?;
        if body["ok"] != true {
            return Err(format!("{path} cannot be read"));
        }
        Ok(body["data"].take())
    }

    /// The start, before it is checked.
    fn describe(
        &self,
        now: &Now,
        lane: Option<&str>,
        prepared: PreparedAgent,
        resolution: &BackendResolution,
    ) -> Result<Launch, String> {
        let offered = self.offered(now);
        let rule = self.model_rule(&now.values, &now.providers, &offered, None)?;
        let offered = rule.permitted();
        let judgment = self.view("/api/judgment")?;
        let who = self.view("/api/settings")?["attribution"].take();
        let bans: Vec<String> = array(&judgment["bans"])
            .filter_map(|ban| Some(ban["label"].as_str()?.to_owned()))
            .collect();
        // Each lane has its own: it may start while the chat does, with other settings.
        let written = lane.map_or_else(
            || self.folder.join("settings"),
            |lane| self.folder.join("lanes").join(lane),
        );
        let overlays = self.overlays(now, &written, &rule, &judgment, &prepared.skills)?;
        let keys = self.keys(now);
        let secrets: BTreeMap<String, String> = self
            .secrets
            .workspace_secrets(&now.workspace)
            .into_iter()
            .map(|(name, value)| (name, value.expose().to_owned()))
            .collect();
        let settings = ASKSAGE.map(|(_, name)| name);
        let hidden: Vec<String> = keys
            .keys()
            .filter(|name| !settings.contains(&name.as_str()))
            .chain(secrets.keys())
            .cloned()
            .collect();
        let base = Base {
            bun: launcher_bun(&self.config.env, &self.config.repo.root)
                .map_err(|e| e.to_string())?,
            own_folder: self.folder.join("starts"),
            repo: self.config.repo.clone(),
            environment: Environment {
                user: self.user(now, resolution),
                only: None,
                keys,
                lucid: self.lucid(now, lane, prepared.env)?,
            },
        };
        let model = if rule.restricts() && !offered.contains(&now.model) {
            offered.first().cloned().unwrap_or_default()
        } else {
            now.model.clone()
        };
        let identity = |key: &str| who[key].as_str().unwrap_or_default().to_owned();
        Ok(Launch {
            omp: self.omp(&base)?,
            base,
            session: match lane {
                None => Session::Chat {
                    instructions: MASTER_APPENDED_POLICY.to_owned(),
                    code_graph: is_on(&now.values, "codeGraphAgent"),
                    secrets,
                },
                Some(_) => Session::Lane {
                    instructions: APPENDED_POLICY.to_owned(),
                    secrets,
                },
            },
            models: models(&rule, offered, &now.providers)?,
            overlays,
            workspace: text(&now.workspace)?,
            model,
            identity: identity("identity"),
            identity_source: identity("source"),
            judge_local_providers: now
                .providers
                .iter()
                .map(|p| p.omp_provider.clone())
                .collect(),
            judge_bans: bans,
            redact: if hidden.is_empty() {
                Redact::Nothing {
                    reason: "no stored key and no secret of the workspace is handed over".into(),
                }
            } else {
                Redact::Names(hidden)
            },
            windows_hide: true,
            max_cost_cents: None,
        })
    }

    /// `LUCID_OMP_ONLY` and no other when it is set, else the first one LUCID was tested with.
    fn omp(&self, base: &Base) -> Result<String, String> {
        let var = |name: &str| {
            let value = self.config.env.get(name).map(|v| v.trim());
            value.filter(|v| !v.is_empty())
        };
        if let Some(only) = var("LUCID_OMP_ONLY") {
            return Ok(only.to_owned());
        }
        let found = find_omp(var("LUCID_OMP_BIN"), base).map_err(|e| e.to_string())?;
        for why in &found.refused {
            log(format_args!("chat: an omp is not used: {why}"));
        }
        Ok(found.resolution.bin)
    }

    /// The settings as they are now.
    /// The repository the engine runs from.
    pub(crate) fn repo_root(&self) -> std::path::PathBuf {
        std::path::PathBuf::from(&self.config.repo.root)
    }

    pub(crate) fn values(&self) -> Result<Object, String> {
        values(&self.settings)
    }

    /// Changes settings that nothing has to follow.
    pub(crate) fn change(&self, edit: impl FnOnce(&mut Object)) -> Result<(), String> {
        self.settings.change(edit).map_err(|e| e.to_string())
    }

    /// The organization's policy, read now.
    pub(crate) fn policy(&self) -> LoadedPolicy {
        load_policy(&self.config.policy)
    }

    /// While the chat is kept to the locked routes, and `session` is not marked for the public web (`sessionMode`): the
    /// hosts that count as inside.
    pub(super) fn inside(&self, session: &str) -> Result<Option<BTreeSet<String>>, String> {
        let values = self.values()?;
        let mode = values.get("sessionModes").map(|modes| &modes[session]);
        if !self.locked(&values) || mode.is_some_and(|mode| mode == "search") {
            return Ok(None);
        }
        let managed = managed_asksage_only(self.policy().policy.config());
        let enclaves = enclaves(&local_providers(&values));
        Ok(Some(enclave_host_set(Some(&enclaves), managed)))
    }

    /// Whether the user or the organization keeps the chat to the locked routes (`asksageLocked`).
    pub(super) fn locked(&self, values: &Object) -> bool {
        let loaded = load_policy(&self.config.policy);
        is_on(values, "asksageOnly") || managed_asksage_only(loaded.policy.config())
    }

    /// Whether the organization leaves full auto to the user.
    pub(super) fn full_auto_allowed(&self) -> bool {
        let loaded = load_policy(&self.config.policy);
        let config = loaded.policy.config();
        [DangerKind::Exec, DangerKind::Egress]
            .into_iter()
            .all(|kind| danger_mode_allowed(kind, config))
    }

    /// Whether this is a Creator build.
    pub(super) fn creator_build(&self) -> bool {
        flavor_info(resolve_build_flavor(Some(&self.config.env), None)).creator_build
    }

    /// `omp-catalog.json`: what omp offered last. None without a data root of its own.
    pub(super) fn catalog(&self) -> Option<PathBuf> {
        let root = self.config.env.get("LUCID_DATA_ROOT").map(String::as_str);
        let root = engine_data_root(root, self.config.home.to_str())?;
        Some(root.join("omp-catalog.json"))
    }

    /// The folder that is chosen now.
    pub(super) fn chosen_folder(&self) -> Option<PathBuf> {
        self.config.workspace.current().ok()
    }

    /// The rule for a turn on `current`, of the models omp offers.
    pub(super) fn turn_rule(&self, offered: &[String], current: &str) -> Result<ModelRule, String> {
        let values = values(&self.settings)?;
        self.model_rule(&values, &local_providers(&values), offered, Some(current))
    }

    /// The rule for the chat's model by the policy of now.
    fn model_rule(
        &self,
        values: &Object,
        providers: &[LocalProviderDef],
        offered: &[String],
        current: Option<&str>,
    ) -> Result<ModelRule, String> {
        let loaded = load_policy(&self.config.policy);
        let managed = loaded
            .policy
            .config()
            .map(|config| {
                // All the rule is made of; the loader has read the rest.
                let mut about = Object::new();
                for key in ["asksageOnly", "models"] {
                    if let Some(value) = config.get(&[key]) {
                        about.insert(key.to_owned(), value.into());
                    }
                }
                ManagedConfig::read(&Value::Object(about))
            })
            .transpose()?;
        let enclaves = enclaves(providers);
        Ok(ModelRule::new(ModelFacts {
            managed: managed
                .as_ref()
                .map_or(Managed::NotManaged, Managed::Config),
            lockdown: if is_on(values, "asksageOnly") {
                Lockdown::On
            } else {
                Lockdown::Off
            },
            local_providers: &enclaves,
            offered,
            current,
        }))
    }

    /// The models omp offered when it ran last (`omp-catalog.json`), then those of the user's own model servers.
    // ponytail: with a managed list and before omp ran once, only the user's own servers are known. Ask omp for its
    // list here if a managed install has to work at once.
    fn offered(&self, now: &Now) -> Vec<String> {
        let read = self.catalog().and_then(|file| std::fs::read(file).ok());
        let catalog: Value = read
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let mut out = Vec::new();
        if catalog["v"] == 1 {
            out = models_of(&catalog["configOptions"]);
        }
        for p in now.providers.iter().filter(|p| p.enabled) {
            for m in &p.models {
                let id = format!("{}/{}", p.omp_provider, m.id);
                if !out.contains(&id) {
                    out.push(id);
                }
            }
        }
        out
    }

    /// Writes the settings files of this start, as `ompConfigs()` does.
    fn overlays(
        &self,
        now: &Now,
        folder: &Path,
        rule: &ModelRule,
        judgment: &Value,
        skills: &Path,
    ) -> Result<ConfigOverlays, String> {
        let failed = |e: std::io::Error| {
            format!("the agent's settings files cannot be written, so it does not start: {e}")
        };
        std::fs::create_dir_all(folder).map_err(failed)?;
        // The engine wrote it where a container of Windows does not read.
        let own = folder.join(skills.file_name().unwrap_or_default());
        std::fs::copy(skills, &own).map_err(failed)?;
        let files = ConfigOverlays {
            judgment: folder.join("lucid-judgment.yml"),
            model_roles: folder.join("lucid-model-roles.yml"),
            result_window: folder.join("lucid-result-window.yml"),
            per_call_model: folder.join("lucid-per-call-model.yml"),
            skills: own,
        };
        let chain: Vec<String> = array(&judgment["chain"])
            .filter_map(|judge| Some(judge.as_str()?.to_owned()))
            .collect();
        write_judgment_overlay(&files.judgment, &chain).map_err(failed)?;
        let heavy = heavy_role_model(&HeavyRoleInput {
            chat_model: &now.model,
            // With a managed list every role has the chat's model.
            locked: rule.restricts(),
            allowed: &|_| true,
        });
        write_model_roles_overlay(&files.model_roles, heavy).map_err(failed)?;
        let setting = now.values.get("resultWindow").unwrap_or(&Value::Null);
        let window = resolve_result_window(
            parse_result_window_setting(setting),
            chat_model_context_window(&now.model, &now.providers),
        );
        write_result_window_overlay(&files.result_window, window.as_ref()).map_err(failed)?;
        let per_call = self.view("/api/per-call-model")?;
        let per_call = per_call["effective"].as_str().unwrap_or("off");
        let text = format!(
            "# Written by LUCID at every omp spawn (P-MODEL.11). Do not edit: Settings > Subagents owns this value.\n\
             task:\n  perCallModel: {per_call}\n"
        );
        std::fs::write(&files.per_call_model, text).map_err(failed)?;
        Ok(files)
    }

    /// The stored keys and the `AskSage` settings (`envFor()`), and the keys of the user's own model servers.
    fn keys(&self, now: &Now) -> BTreeMap<String, String> {
        let stored = now.values.get("keys").and_then(Value::as_object);
        let mut out: BTreeMap<String, String> = stored
            .into_iter()
            .flatten()
            .filter_map(|(name, key)| Some((name, key.as_str()?)))
            .filter(|(name, key)| !key.is_empty() && may_hold_global_env(name))
            .map(|(name, key)| (name.clone(), key.to_owned()))
            .collect();
        for (key, name) in ASKSAGE {
            let value = match now.values.get(key) {
                Some(Value::String(one)) => one.clone(),
                Some(Value::Array(all)) => {
                    let all: Vec<_> = all.iter().filter_map(Value::as_str).collect();
                    all.join(",")
                }
                // A persona is stored as its number.
                Some(Value::Number(one)) => one.to_string(),
                _ => continue,
            };
            if !value.is_empty() {
                out.insert(name.to_owned(), value);
            }
        }
        if let Some(problem) = self.providers.refresh().problem {
            log(format_args!("chat: the vault cannot be read: {problem}"));
        }
        for name in own_servers(&now.providers) {
            if let Some(key) = self
                .providers
                .get(&name)
                .filter(|_| may_hold_global_env(&name))
            {
                out.insert(name, key);
            }
        }
        out
    }

    /// The user's variables, but for those that something else decides: the key of a model server, which may have moved
    /// since, and in a sandbox the way to the network and omp's daemon.
    fn user(&self, now: &Now, resolution: &BackendResolution) -> BTreeMap<String, String> {
        let mut out: BTreeMap<_, _> = self.config.env.clone().into_iter().collect();
        for name in own_servers(&now.providers) {
            out.remove(&name);
        }
        if isolates(resolution) {
            let set = proxy_child_env("");
            let set = set.iter().map(|(name, _)| name.as_str());
            for name in set.chain(["OMP_DAEMON_DIR", "OMP_DAEMON_TCP"]) {
                out.remove(name);
            }
        }
        if let Ok(Backend::AppContainer(_)) = resolution.as_ref().map(|r| &r.backend) {
            // This container has the variables of the start, and the sandbox's own folder and git count in it.
            out.remove("TEMP");
            out.remove("TMP");
            let path = out.entry("PATH".to_owned()).or_default();
            *path = self.git_first(path);
        }
        out
    }

    /// `path` with the git in front that a contained session can start: it asks the engine.
    fn git_first(&self, path: &str) -> String {
        win_grants::path_with(
            path,
            &format!(r"{}\tools\git-broker", self.config.repo.root),
        )
    }

    /// The variables of LUCID's extensions.
    fn lucid(
        &self,
        now: &Now,
        lane: Option<&str>,
        prepared: BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, String>, String> {
        let mut out = prepared;
        let token = (self.agent_token.as_ref()).ok_or("this computer gives no random numbers")?;
        for name in HANDED_ON {
            if let Some(value) = self.config.env.get(name).filter(|v| !v.is_empty()) {
                out.insert(name.to_owned(), value.clone());
            }
        }
        let port = self.config.public_port;
        for (_, link) in out.iter_mut().filter(|(name, _)| name.ends_with("_URL")) {
            *link = with_token(link, token.expose());
        }
        out.insert("LUCID_DEV_URL".into(), format!("http://127.0.0.1:{port}"));
        let link = format!(
            "http://127.0.0.1:{port}/api/agent/open-work?t={}",
            token.expose()
        );
        out.extend(self.open_work.starts(link).map_err(|e| e.to_string())?);
        out.insert(
            "LUCID_INTERJECT_TARGET".into(),
            lane.unwrap_or("master").into(),
        );
        if is_on(&now.values, "developerMode") {
            out.insert("LUCID_ASKSAGE_DEBUG".into(), "1".into());
        }
        if lane.is_none() {
            grants::import_old_list(self);
        }
        if lane.is_none()
            && let Some(own) = secrets::token()
        {
            out.insert(
                "LUCID_SECRET_REQUEST_URL".into(),
                format!("http://127.0.0.1:{port}/api/secret/request"),
            );
            out.insert("LUCID_SECRET_REQUEST_TOKEN".into(), own.expose().to_owned());
            *self
                .secret_token
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(own);
        }
        Ok(out)
    }

    /// The start inside the sandbox of `resolution`, as `lucid` in a terminal makes it.
    fn wrap(
        &self,
        launch: &Launch,
        checked: &Checked,
        workspace: &str,
        resolution: &mut BackendResolution,
    ) -> Result<ContainedSpawn, String> {
        let (env, home) = (&self.config.env, text(&self.config.home)?);
        let spawn = checked.spawn();
        let proxy = self.proxy(&home);
        if proxy.is_none() {
            log(format_args!("chat: {}", lucid_cli::egress::NETWORK_OFF));
        }
        let var = |name: &str| {
            let set = spawn.env.iter().find(|(known, _)| known == name);
            set.map(|(_, value)| value.as_str())
        };
        let programs: Vec<&str> = [launch.omp.as_str(), launch.base.bun.as_str()]
            .into_iter()
            .chain(var("SCANNER_PYTHON"))
            .collect();
        let mut read_only = trusted_folders(&programs, var("LUCID_SCANNER_DIR"), &home, workspace);
        // What this start was told, and the other process that answers: the agent may write in the home folder, but
        // not there. A mount needs its folder.
        let other = self.folder.with_file_name("engine-side");
        std::fs::create_dir_all(&other)
            .map_err(|e| format!("{} cannot be made: {e}", other.display()))?;
        read_only.push(text(&self.folder)?);
        read_only.push(text(&other)?);
        let daemons = Daemons::find(env, &home);
        let backend = resolution.as_ref().map_err(Clone::clone)?;
        let daemon_dir = backend.backend.cover().and_then(|by| daemons.prepare(by));
        let argv: Vec<String> = std::iter::once(&spawn.cmd)
            .chain(&spawn.args)
            .cloned()
            .collect();
        let start_env: HashMap<String, String> = spawn.env.iter().cloned().collect();
        let windows = if backend.backend.on_windows() {
            self.windows_folders(launch, &argv, workspace, &start_env, &backend.backend)?
        } else {
            WindowsGrants::default()
        };
        let cwd = text(&spawn.cwd)?;
        let ctx = SandboxCtx {
            workspace: workspace.to_owned(),
            start_folder: Some(cwd.clone()),
            proxy,
            install_roots: install_folders(
                &self.config.repo.root,
                Some(&launch.base.bun),
                None,
                env,
                &home,
            ),
            read_only,
            hidden: discovery_files(env, &home)
                .iter()
                .map(|file| text(file))
                .collect::<Result<_, _>>()?,
            engine_files: None,
            daemons,
            daemon_dir,
            home,
            windows,
        };
        let start = |plan: SandboxPlan| {
            let mut env = start_env.clone();
            env.extend(plan.env);
            run::Launch {
                cmd: plan.cmd,
                args: plan.args,
                cwd: cwd.clone(),
                env,
                breakaway: Breakaway::Forbidden,
            }
        };
        // The agent starts inside the container either way. The check only says beforehand why it would not, so one
        // like the last that worked goes without, as in TypeScript. Its answer counts until the next start.
        let boots = |launch: &run::Launch| {
            let facts = start_facts(&launch.cmd, &argv, &ctx);
            let known = {
                let mut checks = self.checks();
                checks.last = Some(facts);
                checks.good.take() == Some(facts)
            };
            if known {
                return Ok(());
            }
            let began = Instant::now();
            let answer = boots_here(launch);
            let ms = began.elapsed().as_millis();
            log(format_args!(
                "chat: the check of the container took {ms} ms"
            ));
            answer
        };
        match run::decide(&argv, &ctx, resolution, &start, &boots) {
            SandboxDecision::Spawn { plan, .. } => {
                // The request of a container of Windows holds the session's variables.
                let request = plan.args.clone();
                Ok(ContainedSpawn {
                    cmd: plan.cmd,
                    args: plan.args,
                    env: plan.env,
                    release: Some(Box::new(move || mxc::release(&request))),
                })
            }
            SandboxDecision::Refuse { reason } => Err(reason),
            _ => Err("the sandbox gave an answer that is not known here".to_owned()),
        }
    }

    /// The folders and variables of a container of Windows: what omp needs, what this start was told, and what the
    /// user gave the agent for good.
    fn windows_folders(
        &self,
        launch: &Launch,
        argv: &[String],
        workspace: &str,
        env: &HashMap<String, String>,
        backend: &Backend,
    ) -> Result<WindowsGrants, String> {
        let home = text(&self.config.home)?;
        let mut given = windows_host::grants(&GrantsAsk {
            repo: &self.config.repo.root,
            home: &home,
            workspace,
            bun: Some(&launch.base.bun),
            omp: omp_entry_of(argv),
            env,
        })?;
        given.rx.push(text(&self.folder)?);
        // The other container reads the folder's own access list, where the user's answer is already.
        if matches!(backend, Backend::Mxc(_)) {
            let now = Folders {
                rx: given.rx.clone(),
                rw: given.rw.clone(),
            };
            match self.runtime.block_on(self.calls.chat_folders(&now)) {
                Ok(more) => {
                    given.rx.extend(more.rx);
                    given.rw.extend(more.rw);
                }
                Err(e) => log(format_args!(
                    "chat: the agent starts without the folders it was given: {e}"
                )),
            }
        }
        Ok(given)
    }

    /// Whether a folder can be given to the agent for good: a container of Windows is given folders with the helper.
    pub(super) fn gives_folders(&self) -> Result<(), String> {
        if !cfg!(windows) {
            return Err("a folder can be granted for good only on Windows".to_owned());
        }
        let helper = Path::new(&self.config.repo.root).join("bin/lucid-appcontainer.exe");
        if !helper.exists() {
            return Err("the bundled lucid-appcontainer helper is missing".to_owned());
        }
        Ok(())
    }

    /// The proxy of this process, for every contained agent of it.
    fn proxy(&self, home: &str) -> Option<SandboxProxy> {
        let file = AuditFile::live(&self.config.env, home);
        let bind = Bind {
            dns_port: 53,
            ..Bind::default()
        };
        let started = ensure_egress_proxy(Some(audit_sink(move |a| file.write(a))), bind);
        let at = self.runtime.block_on(started)?;
        Some(SandboxProxy {
            resolv_conf_path: at
                .resolv_conf_to_bind()
                .map(|file| file.to_string_lossy().into_owned()),
            http_proxy_url: at.http_proxy_url,
        })
    }
}

/// What the agent of `argv` and its container are made of: the programs as they are on disk, the folders and the
/// variables it is given, the proxy. Only what is new at each start is left out.
fn start_facts(container: &str, argv: &[String], ctx: &SandboxCtx) -> Facts {
    let head = &argv[..omp_head_length(argv)];
    let on_disk: Vec<_> = head
        .iter()
        .map(String::as_str)
        .chain([container])
        .map(|file| {
            let file = std::fs::metadata(file).ok();
            file.map(|f| (f.len(), f.modified().ok()))
        })
        .collect();
    let start = ctx.start_folder.as_deref().unwrap_or_default();
    // Bun is told the files LUCID wrote there.
    let head: Vec<_> = (head.iter())
        .map(|arg| {
            if start.is_empty() {
                arg.clone()
            } else {
                arg.replace(start, "START")
            }
        })
        .collect();
    // In order: they come out of a map.
    let env: BTreeMap<_, _> = (ctx.windows.env.iter())
        .filter(|(name, value)| name != OPEN_WORK_SPAWN && value != start)
        .map(|(name, value)| (name, value))
        .collect();
    let SandboxCtx {
        workspace,
        start_folder: _,
        home,
        proxy,
        install_roots,
        read_only,
        hidden,
        engine_files,
        daemons,
        daemon_dir,
        windows,
    } = ctx;
    let given = (
        (workspace, home, proxy, install_roots, read_only),
        (hidden, engine_files, daemons, daemon_dir),
        (&windows.rx, &windows.rw, &windows.tmp_dir, env),
    );
    Sha256::digest(format!("{container:?} {head:?} {on_disk:?} {given:?}")).into()
}

/// Whether this machine has a sandbox to start the agent in.
fn isolates(resolution: &BackendResolution) -> bool {
    resolution.as_ref().is_ok_and(|r| r.backend.isolates())
}

/// The settings with their secrets.
fn values(settings: &SettingsGroup) -> Result<Object, String> {
    settings
        .stored()
        .map_err(|e| format!("the settings cannot be read: {e}"))
}

fn local_providers(values: &Object) -> Vec<LocalProviderDef> {
    let listed = values.get("localProviders").and_then(Value::as_array);
    let listed = listed.into_iter().flatten();
    listed.filter_map(LocalProviderDef::from_json).collect()
}

fn enclaves(providers: &[LocalProviderDef]) -> Vec<EnclaveProviderRef> {
    providers
        .iter()
        .map(|p| EnclaveProviderRef {
            omp_provider: p.omp_provider.clone(),
            enabled: p.enabled,
            enclave: p.enclave,
            base_url: Some(p.base_url.clone()),
        })
        .collect()
}

/// The variables that hold the keys of the user's own model servers.
fn own_servers(providers: &[LocalProviderDef]) -> impl Iterator<Item = String> + '_ {
    providers
        .iter()
        .map(|p| provider_env_var(&p.omp_provider, &p.id))
}

/// Who decides about models: with a lock or a list of the organization nobody but them.
fn models(
    rule: &ModelRule,
    permitted: Vec<String>,
    providers: &[LocalProviderDef],
) -> Result<Models, String> {
    if !rule.restricts() {
        return Ok(Models::Free);
    }
    if permitted.is_empty() {
        return Err(
            "none of the models known here is permitted by the lockdown or your organization's policy"
                .to_owned(),
        );
    }
    let addresses = providers.iter().filter(|p| p.enabled);
    Ok(Models::Managed(Permitted {
        models: permitted,
        addresses: addresses
            .map(|p| (p.omp_provider.clone(), p.base_url.clone()))
            .collect(),
        roles: BTreeMap::new(),
    }))
}

/// The models in omp's `configOptions`.
pub(super) fn models_of(options: &Value) -> Vec<String> {
    let model = array(options).find(|option| option["id"] == "model");
    let listed = model.into_iter().flat_map(|m| array(&m["options"]));
    // An option, or a group of them.
    listed
        .flat_map(|option| array(&option["options"]).chain([option]))
        .filter_map(|o| Some(o["value"].as_str()?.to_owned()))
        .collect()
}

fn is_on(values: &Object, key: &str) -> bool {
    values.get(key) == Some(&Value::Bool(true))
}

pub(super) fn array(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn text(path: &Path) -> Result<String, String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("{} is not a name LUCID can hand on", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(start: &str, word: &str) -> SandboxCtx {
        let var = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        SandboxCtx {
            workspace: "/ws".into(),
            start_folder: Some(start.into()),
            home: "/home".into(),
            proxy: None,
            install_roots: Vec::new(),
            read_only: Vec::new(),
            hidden: Vec::new(),
            engine_files: None,
            daemons: Daemons::default(),
            daemon_dir: None,
            windows: WindowsGrants {
                rw: vec!["/ws".into()],
                env: vec![
                    var(OPEN_WORK_SPAWN, word),
                    var("LUCID_START_FOLDER", start),
                    var("PATH", "/bin"),
                ],
                ..WindowsGrants::default()
            },
        }
    }

    #[test]
    fn a_start_is_like_the_last_one_only_with_the_same_programs_folders_and_variables() {
        let program = std::env::temp_dir().join(format!("lucid-facts-{}", std::process::id()));
        std::fs::write(&program, "one").expect("written");
        let (bun, omp) = (text(&program).expect("a name"), "/omp/cli.js");
        let facts = |ctx: &SandboxCtx| {
            let config = format!(
                "--config={}/bunfig.toml",
                ctx.start_folder.as_deref().expect("one")
            );
            let argv = [bun.clone(), config, omp.to_owned(), "acp".to_owned()];
            start_facts("/helper", &argv, ctx)
        };
        let first = facts(&ctx("/starts/1", "a"));
        let mut again = ctx("/starts/2", "b");
        again.windows.env.reverse();
        assert_eq!(first, facts(&again));

        let mut other = ctx("/starts/2", "b");
        other.windows.rw.push("/given".into());
        assert_ne!(first, facts(&other));
        let mut other = ctx("/starts/2", "b");
        other.windows.env[2].1 = "/other".into();
        assert_ne!(first, facts(&other));
        let mut other = ctx("/starts/2", "b");
        other.workspace = "/elsewhere".into();
        assert_ne!(first, facts(&other));

        std::fs::write(&program, "another one").expect("written");
        let changed = facts(&ctx("/starts/1", "a"));
        std::fs::remove_file(&program).expect("removed");
        assert_ne!(first, changed);
    }
}
