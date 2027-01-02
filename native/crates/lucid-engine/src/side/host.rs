// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! How the short-answer process is started: settings, keys, the policy, the folder and the sandbox, read again for
//! every start. The chat's start ([`crate::chat::launch`]) does the same for its session and gives out only that one.
// ponytail: the sandbox wrap and the key list are written a second time here, from chat/launch.rs. Share them from
// there once one owner has both.

use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use lucid_base::owned_child::Breakaway;
use lucid_base::repo_root::RepoResolution;
use lucid_cli::data_root::discovery_files;
use lucid_cli::egress::AuditFile;
use lucid_cli::omp_launch::omp_entry_of;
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
use lucid_models::acp::{AcpSpawn, ContainedSpawn};
use lucid_models::local_providers::{LocalProviderDef, provider_env_var};
use lucid_models::model_roles::{HeavyRoleInput, heavy_role_model, write_model_roles_overlay};
use lucid_models::omp_start::{
    Base, Carries, ConfigOverlays, Environment, Isolation, Launch, Models, Permitted, Redact,
    Sandbox, Session, find_omp,
};
use lucid_models::result_window::{
    chat_model_context_window, parse_result_window_setting, resolve_result_window,
    write_result_window_overlay,
};
use lucid_models::short_answers::{self, Lockdown, Managed, ManagedConfig, ModelFacts, ModelRule};
use lucid_policy::egress_proxy::{Bind, audit_sink, ensure_egress_proxy};
use lucid_policy::judgment_policy::write_judgment_overlay;
use lucid_policy::lockdown_route::EnclaveProviderRef;
use lucid_policy::managed_config::{PolicySources, load_policy, managed_asksage_only};
use lucid_settings::change::Object;
use lucid_vault::engine_vault::EngineVault;
use lucid_vault::env_name_policy::may_hold_global_env;
use lucid_vault::meetings_hub::{
    HubRequest, HubResponse, HubTransport, HubTransportError, MeetingHub,
};
use lucid_vault::secret_fallback::HostEnv;
use lucid_vault::vault_store::VaultStore;
use serde_json::Value;
use tokio::runtime::Handle;

use crate::engine::TOKENS;
use crate::internal::InternalCalls;
use crate::log::log;
use crate::settings::{Answer, Asked, SettingsGroup};
use crate::workspace::Workspace;

/// Variables of this program that LUCID's extensions read. None of them opens a route.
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
    /// An unused process is ended after this long.
    pub idle: Duration,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The environment holds credentials.
        f.debug_struct("Config").finish_non_exhaustive()
    }
}

/// No meeting hub is asked for a start.
struct NoHub;

impl HubTransport for NoHub {
    fn send(&self, _: &HubRequest) -> Result<HubResponse, HubTransportError> {
        Err(HubTransportError)
    }
}

/// What the process is made from, which its host and the groups read.
pub(super) struct Shared {
    config: Config,
    settings: Arc<SettingsGroup>,
    pub(super) calls: InternalCalls,
    pub(super) runtime: Handle,
    /// `<data root>/engine-side`: the folder of the starts and the settings files written for them.
    folder: PathBuf,
    providers: Arc<VaultEnv>,
    /// The models the TypeScript engine offered when it was last asked.
    offered: Mutex<Vec<String>>,
    /// The start being made, for the question about its sandbox.
    next: Mutex<Option<(Launch, BackendResolution)>>,
}

/// Everything read for one start.
struct Now {
    values: Object,
    providers: Vec<LocalProviderDef>,
    workspace: PathBuf,
    /// The last chat model, empty when unknown.
    model: String,
}

impl Shared {
    pub(super) fn new(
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
        let folder = Path::new(&root).join("engine-side");
        let host = HostEnv {
            env: config.env.clone(),
            ..HostEnv::current()
        };
        let read = Arc::clone(&settings);
        let providers = Arc::new(VaultEnv::new(
            Arc::new(VaultStore::new(vault)),
            Arc::new(MeetingHub::new(Arc::new(NoHub), host.clone(), "")),
            host,
            // Not omp's own file, which the owner of the settings writes: only the keys are of use here.
            folder.join("models.yml"),
            move || {
                let mut out = EnvSettings::default();
                match values(&read) {
                    Ok(values) => out.local_providers = local_providers(&values),
                    Err(e) => log(format_args!("side: {e}")),
                }
                out
            },
        ));
        Self {
            config,
            settings,
            calls,
            runtime,
            folder,
            providers,
            offered: Mutex::default(),
            next: Mutex::default(),
        }
    }

    pub(super) const fn idle(&self) -> Duration {
        self.config.idle
    }

    pub(super) fn offer(&self, models: Vec<String>) {
        *lock(&self.offered) = models;
    }

    pub(super) fn locked(&self) -> bool {
        values(&self.settings).map_or(true, |values| self.is_locked(&values))
    }

    fn is_locked(&self, values: &Object) -> bool {
        let loaded = load_policy(&self.config.policy);
        is_on(values, "asksageOnly") || managed_asksage_only(loaded.policy.config())
    }

    pub(super) fn key(&self, name: &str) -> Option<String> {
        let values = values(&self.settings).ok()?;
        let key = values.get("keys")?.get(name)?.as_str()?;
        (!key.is_empty()).then(|| key.to_owned())
    }

    /// Takes in what a process that runs already was given, so that a change of it ends that process.
    pub(super) fn stamp(&self, into: &mut impl Hasher) {
        match self.now() {
            Ok(now) => {
                self.keys(&now).hash(into);
                self.is_locked(&now.values).hash(into);
                now.workspace.hash(into);
            }
            // The start says why.
            Err(why) => why.hash(into),
        }
    }

    /// The rule for a question on `current`, of all models known here.
    pub(super) fn rule(&self, current: Option<&str>) -> Result<ModelRule, String> {
        let values = values(&self.settings)?;
        let offered = self.known(&local_providers(&values));
        self.rule_for(&values, &offered, current)
    }

    /// The same of these models only.
    pub(super) fn rule_of(
        &self,
        offered: &[String],
        current: Option<&str>,
    ) -> Result<ModelRule, String> {
        self.rule_for(&values(&self.settings)?, offered, current)
    }

    fn rule_for(
        &self,
        values: &Object,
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
        let enclaves = enclaves(&local_providers(values));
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

    /// What the TypeScript engine offered last, then the models of the user's own model servers.
    fn known(&self, providers: &[LocalProviderDef]) -> Vec<String> {
        let mut out = lock(&self.offered).clone();
        for p in providers.iter().filter(|p| p.enabled) {
            for m in &p.models {
                let id = format!("{}/{}", p.omp_provider, m.id);
                if !out.contains(&id) {
                    out.push(id);
                }
            }
        }
        out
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
    fn describe(&self, resolution: &BackendResolution, now: &Now) -> Result<Launch, String> {
        // Also where the TypeScript engine keeps one active sign-in per provider and refuses a start while the
        // folder moves.
        let prepared = self
            .runtime
            .block_on(self.calls.prepare_agent(&now.workspace))
            .map_err(|e| format!("the agent could not be prepared: {e}"))?;
        let offered = self.known(&now.providers);
        let rule = self.rule_for(&now.values, &offered, None)?;
        let permitted = rule.permitted();
        let judgment = self.view("/api/judgment")?;
        let who = self.view("/api/settings")?["attribution"].take();
        let bans = judgment["bans"].as_array().into_iter().flatten();
        let bans: Vec<String> = bans
            .filter_map(|ban| Some(ban["label"].as_str()?.to_owned()))
            .collect();
        let overlays = self.overlays(now, &rule, &judgment, &prepared.skills)?;
        let keys = self.keys(now);
        let settings = ASKSAGE.map(|(_, name)| name);
        let hidden: Vec<String> = keys
            .keys()
            .filter(|name| !settings.contains(&name.as_str()))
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
                lucid: self.lucid(now),
            },
        };
        let model = if rule.restricts() && !permitted.contains(&now.model) {
            permitted.first().cloned().unwrap_or_default()
        } else {
            now.model.clone()
        };
        let identity = |key: &str| who[key].as_str().unwrap_or_default().to_owned();
        Ok(Launch {
            omp: self.omp(&base)?,
            base,
            session: Session::ShortAnswer,
            models: models(&rule, permitted, &now.providers)?,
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
                    reason: "no stored key is handed over".into(),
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
            log(format_args!("side: an omp is not used: {why}"));
        }
        Ok(found.resolution.bin)
    }

    /// Writes the settings files of this start, as `ompConfigs()` does.
    fn overlays(
        &self,
        now: &Now,
        rule: &ModelRule,
        judgment: &Value,
        skills: &Path,
    ) -> Result<ConfigOverlays, String> {
        let folder = self.folder.join("settings");
        let failed = |e: std::io::Error| {
            format!("the agent's settings files cannot be written, so it does not start: {e}")
        };
        std::fs::create_dir_all(&folder).map_err(failed)?;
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
        let chain = judgment["chain"].as_array().into_iter().flatten();
        let chain: Vec<String> = chain
            .filter_map(|judge| Some(judge.as_str()?.to_owned()))
            .collect();
        write_judgment_overlay(&files.judgment, &chain).map_err(failed)?;
        let heavy = heavy_role_model(&HeavyRoleInput {
            chat_model: &now.model,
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
        // No tool, so no sub-agent either.
        let off =
            "# Written by LUCID at every omp spawn (P-MODEL.11).\ntask:\n  perCallModel: off\n";
        std::fs::write(&files.per_call_model, off).map_err(failed)?;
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
            log(format_args!("side: the vault cannot be read: {problem}"));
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
            let git = format!(r"{}\tools\git-broker", self.config.repo.root);
            *path = win_grants::path_with(path, &git);
        }
        out
    }

    /// The variables of LUCID's extensions. No address of a route and no token: there is no tool to use one.
    fn lucid(&self, now: &Now) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for name in HANDED_ON {
            if let Some(value) = self.config.env.get(name).filter(|v| !v.is_empty()) {
                out.insert(name.to_owned(), value.clone());
            }
        }
        if is_on(&now.values, "developerMode") {
            out.insert("LUCID_ASKSAGE_DEBUG".into(), "1".into());
        }
        out
    }

    /// The start inside the sandbox of `resolution`, as `lucid` in a terminal makes it.
    fn wrap(
        &self,
        launch: &Launch,
        spawn: &AcpSpawn,
        resolution: &mut BackendResolution,
    ) -> Result<ContainedSpawn, String> {
        let (env, home) = (&self.config.env, text(&self.config.home)?);
        let workspace = launch.workspace.as_str();
        let proxy = self.proxy(&home);
        if proxy.is_none() {
            log(format_args!("side: {}", lucid_cli::egress::NETWORK_OFF));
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
        let other = self.folder.with_file_name("engine-chat");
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
            let mut given = windows_host::grants(&GrantsAsk {
                repo: &self.config.repo.root,
                home: &home,
                workspace,
                bun: Some(&launch.base.bun),
                omp: omp_entry_of(&argv),
                env: &start_env,
            })?;
            given.rx.push(text(&self.folder)?);
            given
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
        let boots = |launch: &run::Launch| {
            let began = Instant::now();
            let answer = boots_here(launch);
            let ms = began.elapsed().as_millis();
            log(format_args!(
                "side: the check of the container took {ms} ms"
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

/// What the short-answer process asks before it starts.
pub(super) struct Host(pub(super) Arc<Shared>);

impl short_answers::Host for Host {
    fn workspace(&self) -> String {
        let folder = self.0.config.workspace.current().ok();
        folder
            .and_then(|folder| folder.to_str().map(str::to_owned))
            .unwrap_or_default()
    }

    fn models(&self) -> Result<ModelRule, String> {
        let values = values(&self.0.settings)?;
        let current = values.get("lastModel").and_then(Value::as_str);
        let offered = self.0.known(&local_providers(&values));
        self.0.rule_for(&values, &offered, current)
    }

    fn launch(&self) -> Result<Launch, String> {
        let now = self.0.now()?;
        let home = self.0.config.home.to_string_lossy();
        let resolution = live_resolution(&home, &text(&now.workspace)?);
        let launch = self.0.describe(&resolution, &now)?;
        *lock(&self.0.next) = Some((launch.clone(), resolution));
        Ok(launch)
    }

    fn sandbox(&self, start: &AcpSpawn) -> Result<Sandbox, String> {
        let (launch, mut resolution) = lock(&self.0.next).take().ok_or("no start was described")?;
        if isolates(&resolution) {
            let wrapped = self.0.wrap(&launch, start, &mut resolution)?;
            return Ok(Sandbox::Wrapped {
                start: wrapped,
                carries: Carries::Arguments,
            });
        }
        let reason = resolution.map_or_else(|why| why, |r| r.disclosure(host_platform()).join(" "));
        log(format_args!("side: {reason}"));
        Ok(Sandbox::Unavailable {
            reason,
            isolation: if require_isolation() {
                Isolation::Required
            } else {
                Isolation::NotRequired
            },
        })
    }

    fn refused(&self, reason: &str) {
        self.0.refused("complete-lockdown", reason);
    }
}

/// Every lock here only guards a value that is whole after each write.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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

fn is_on(values: &Object, key: &str) -> bool {
    values.get(key) == Some(&Value::Bool(true))
}

fn text(path: &Path) -> Result<String, String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("{} is not a name LUCID can hand on", path.display()))
}
