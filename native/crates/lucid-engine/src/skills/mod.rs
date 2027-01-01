// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `skills` of the owner table, answered by this program: the skill directory, import, registry install,
//! publish, user commands and Skill Studio's draft, as `desktop/dev.ts` answers them. The routes themselves are
//! `lucid_skills::routes`; what they need from around them is in `host`.
//!
//! Every route takes the UI token in its header only. A route that works on the current workspace is answered once the
//! TypeScript engine has come up in this run: it moves an old settings file to its new place at its start, and before
//! that the settings are not where this program reads them.

mod host;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hyper::StatusCode;
use lucid_base::origin_guard::token_valid;
use lucid_policy::json::Value;
use lucid_policy::managed_config::{Policy, PolicySources, load_policy};
use lucid_skills::host::SkillsHost as Around;
use lucid_skills::lock::Locks;
use lucid_skills::registry_install::{TrustedKey, trusted_keys};
use lucid_skills::routes::{
    Companion, SkillsRoutes, skill_activated, skill_studio_draft, skills_import, skills_inspect,
    skills_list, skills_overrides, skills_publish, skills_registry_install, skills_remove,
    skills_rescan, skills_set, usercommand_create, usercommand_delete, usercommand_list,
};
use lucid_skills::scan_log::ScanLog;
use lucid_skills::skill_publish::{
    PolicyFile, PublishPolicy, RemotePublishers, RemoteTarget, SkillRegistryConfig, publish_refusal,
};
use lucid_workspace::agent_folder::real_path;

use crate::internal::InternalCalls;
use crate::log::log;
use crate::workspace::Workspace;

pub(crate) use host::{AtWork, ChatStatus, RequestHost, SkillsHost};

/// What the group is given at the start.
#[derive(Clone)]
#[expect(
    clippy::exhaustive_structs,
    reason = "built field by field by the program and its tests"
)]
pub struct Config {
    /// The user's home folder.
    pub home: PathBuf,
    /// The checkout or install folder of the TypeScript engine, its working folder.
    pub folder: PathBuf,
    /// The settings file ([`crate::workspace::settings_file`]).
    pub settings: PathBuf,
    /// The environment the TypeScript engine gets.
    pub env: HashMap<String, String>,
    /// Where the organization's policy may come from.
    pub policy: PolicySources,
    /// The UI token of this start.
    pub ui_token: String,
}

/// Without the environment and the token, which are secrets.
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("home", &self.home)
            .field("folder", &self.folder)
            .finish_non_exhaustive()
    }
}

/// What the routes of every request are made of, apart from its workspace and host.
struct Shared {
    home: PathBuf,
    builtin_dir: PathBuf,
    state_dir: PathBuf,
    verdicts: Arc<ScanLog>,
    registry: Arc<dyn Fn() -> Option<SkillRegistryConfig> + Send + Sync>,
    remotes: Arc<RemotePublishers>,
    policy: PublishPolicy,
    trusted_keys: Arc<dyn Fn() -> Vec<TrustedKey> + Send + Sync>,
}

impl Shared {
    /// The routes of one request.
    fn routes(&self, workspace: PathBuf, host: Arc<dyn Around>) -> SkillsRoutes {
        SkillsRoutes {
            workspace,
            home: self.home.clone(),
            builtin_dir: self.builtin_dir.clone(),
            state_dir: self.state_dir.clone(),
            verdicts: Arc::clone(&self.verdicts),
            registry: Arc::clone(&self.registry),
            remotes: Arc::clone(&self.remotes),
            policy: Arc::clone(&self.policy),
            trusted_keys: Arc::clone(&self.trusted_keys),
            host,
        }
    }
}

/// The group's state.
pub struct Skills {
    shared: Shared,
    host: Arc<SkillsHost>,
    workspace: Workspace,
    companion: Companion,
    ui_token: String,
    /// The TypeScript engine has come up once in this run.
    engine_came_up: AtomicBool,
}

impl std::fmt::Debug for Skills {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Skills").finish_non_exhaustive()
    }
}

/// What a request of the group asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plan {
    /// `/api/skills` with any method but `POST`.
    List,
    /// `POST /api/skills`.
    Set,
    /// `/api/skills/overrides` with any method.
    Overrides,
    Import,
    Inspect,
    Rescan,
    Remove,
    Install,
    Publish,
    Draft,
    Activated,
    /// `GET /api/usercommand`.
    Commands,
    /// `POST /api/usercommand`.
    Create,
    /// `POST /api/usercommand/delete`.
    Delete,
}

impl Plan {
    /// Whether the answer depends on the current workspace.
    pub(crate) fn needs_workspace(self) -> bool {
        !matches!(self, Self::Set | Self::Overrides | Self::Activated)
    }
}

/// An answer, by how the TypeScript engine writes it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    /// `json(..)`: status 200, not to be cached.
    Json(String),
    /// `Response.json(..)` with another status.
    Status(StatusCode, String),
    /// The request has no route.
    NotFound,
    /// The route depends on what the TypeScript engine was asked and did not say, for this reason. Nothing was
    /// changed.
    Unasked(String),
}

impl Answer {
    /// What the engine says to a request its handler throws on.
    pub(crate) fn internal_error() -> Self {
        Self::Json(r#"{"ok":false,"error":"internal error"}"#.to_owned())
    }
}

impl From<lucid_skills::routes::Answer> for Answer {
    fn from(answer: lucid_skills::routes::Answer) -> Self {
        match StatusCode::from_u16(answer.status) {
            Ok(StatusCode::OK) => Self::Json(answer.body),
            // Where the original throws, the routes say 500.
            Ok(StatusCode::INTERNAL_SERVER_ERROR) | Err(_) => Self::internal_error(),
            Ok(status) => Self::Status(status, answer.body),
        }
    }
}

impl Skills {
    /// The group on the files that `config` names, with `calls` as the way to the engine. Reads nothing yet.
    pub fn new(config: Config, calls: InternalCalls) -> Self {
        let Config {
            home,
            folder,
            settings,
            env,
            policy,
            ui_token,
        } = config;
        // With its links resolved, as the TypeScript engine knows its own folder.
        let folder = folder
            .to_str()
            .and_then(|f| real_path(f).ok())
            .map_or(folder, PathBuf::from);
        // A relative path in a variable is read from the engine's folder.
        let named = |name: &str| {
            let value = env.get(name).filter(|v| !v.is_empty());
            value.map(|v| folder.join(v))
        };
        let omp = home.join(".omp");
        // Beside the settings file the variable names, and nowhere else beside one (`stateDir` of the switches).
        let state_dir = named("LUCID_GUI_SETTINGS_FILE")
            .and_then(|_| settings.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| omp.clone());
        let scans =
            named("LUCID_SKILL_SCAN_PATH").unwrap_or_else(|| omp.join("lucid-skill-scans.jsonl"));
        let inline = env.get("LUCID_SKILL_REGISTRY_KEYS");
        let inline = inline.filter(|v| !v.is_empty()).cloned();
        let key_file = named("LUCID_SKILL_REGISTRY_KEYS_PATH")
            .unwrap_or_else(|| omp.join("lucid-registry-keys.json"));
        let companion = match env.get("LUCID_COMPANION") {
            Some(v) if v == "1" => Companion::Yes,
            _ => Companion::No,
        };
        let host = Arc::new(SkillsHost::new(
            env,
            &folder,
            omp.join("lucid-events.ndjson"),
            calls,
        ));
        let shared = Shared {
            home: home.clone(),
            builtin_dir: folder.join("skills").join("builtin"),
            state_dir,
            verdicts: Arc::new(ScanLog::new(scans, Locks::of_home(&home))),
            registry: registry(policy.clone(), omp.join("skill-registry"), folder.clone()),
            remotes: Arc::new(RemotePublishers::default()),
            policy: publish_policy(policy),
            trusted_keys: keys(inline, key_file),
        };
        Self {
            shared,
            host,
            workspace: Workspace::new(home, folder, settings),
            companion,
            ui_token,
            engine_came_up: AtomicBool::new(false),
        }
    }

    /// What a request of the group asks; `None` for one the group does not have.
    pub(crate) fn plan(method: &str, path: &str) -> Option<Plan> {
        Some(match (method, path) {
            ("POST", "/api/skills") => Plan::Set,
            (_, "/api/skills") => Plan::List,
            (_, "/api/skills/overrides") => Plan::Overrides,
            ("POST", "/api/skills/import") => Plan::Import,
            ("POST", "/api/skills/inspect") => Plan::Inspect,
            ("POST", "/api/skills/rescan") => Plan::Rescan,
            ("POST", "/api/skills/remove") => Plan::Remove,
            ("POST", "/api/skills/registry/install") => Plan::Install,
            ("POST", "/api/skills/publish") => Plan::Publish,
            ("POST", "/api/skill-studio/draft") => Plan::Draft,
            ("POST", "/api/skill/activated") => Plan::Activated,
            ("GET", "/api/usercommand") => Plan::Commands,
            ("POST", "/api/usercommand") => Plan::Create,
            ("POST", "/api/usercommand/delete") => Plan::Delete,
            _ => return None,
        })
    }

    /// Whether `token`, the request's `x-lucid-token`, opens the group's routes.
    pub(crate) fn opens(&self, token: Option<&str>) -> bool {
        token_valid(token, &self.ui_token)
    }

    pub(crate) fn ui_token(&self) -> &str {
        &self.ui_token
    }

    /// How the group asks whether a chat turn runs. Without it every turn counts as running.
    pub(crate) fn ask_chat(&self, at_work: AtWork) {
        self.host.ask_chat(at_work);
    }

    pub(crate) fn ask_with(&self, chat_status: ChatStatus) {
        self.host.ask_with(chat_status);
    }

    /// Notes that the TypeScript engine has come up.
    pub(crate) fn engine_is_up(&self) {
        self.engine_came_up.store(true, Ordering::Release);
    }

    /// Whether [`Skills::engine_is_up`] was ever said.
    pub(crate) fn engine_came_up(&self) -> bool {
        self.engine_came_up.load(Ordering::Acquire)
    }

    /// The answer to `plan`, with the request's `body`. Blocks: call it on a thread of the runtime that may.
    pub(crate) fn answer(&self, plan: Plan, body: &[u8]) -> Answer {
        let workspace = if plan.needs_workspace() {
            match self.workspace.current() {
                Ok(now) => now,
                Err(e) => {
                    log(format_args!("skills: the settings cannot be read: {e}"));
                    return Answer::internal_error();
                }
            }
        } else {
            PathBuf::new()
        };
        let around = Arc::new(RequestHost::new(Arc::clone(&self.host)));
        let host: Arc<dyn Around> = Arc::<RequestHost>::clone(&around);
        let routes = self.shared.routes(workspace, host);
        let route: fn(&SkillsRoutes, &[u8]) -> lucid_skills::routes::Answer = match plan {
            Plan::Overrides => {
                let off = skills_overrides(&routes, self.companion);
                return off.map_or(Answer::NotFound, Answer::from);
            }
            Plan::List => skills_list,
            Plan::Set => skills_set,
            Plan::Import => skills_import,
            Plan::Inspect => skills_inspect,
            Plan::Rescan => skills_rescan,
            Plan::Remove => skills_remove,
            Plan::Install => skills_registry_install,
            Plan::Publish => skills_publish,
            Plan::Draft => skill_studio_draft,
            Plan::Activated => skill_activated,
            Plan::Commands => usercommand_list,
            Plan::Create => usercommand_create,
            Plan::Delete => usercommand_delete,
        };
        let answer = route(&routes, body);
        match around.unasked() {
            Some(why) => Answer::Unasked(why.to_owned()),
            None => answer.into(),
        }
    }
}

/// The organization's `skillRegistry` settings, with the local store where the TypeScript engine has it: `store`,
/// unless the policy names one. A relative one is below the engine's folder.
fn registry(
    sources: PolicySources,
    store: PathBuf,
    folder: PathBuf,
) -> Arc<dyn Fn() -> Option<SkillRegistryConfig> + Send + Sync> {
    Arc::new(move || {
        let loaded = load_policy(&sources);
        let policy = loaded.policy.config();
        let settings = policy.and_then(|c| c.get(&["skillRegistry"]));
        let get = |key| settings.and_then(|s| s.get(key));
        let local = get("localRoot")
            .and_then(|r| r.as_str())
            .filter(|r| !r.is_empty())
            .map_or_else(|| store.clone(), |r| folder.join(r));
        let remotes = get("remotes").and_then(|r| r.as_array());
        let remotes = remotes.into_iter().flatten().filter_map(|remote| {
            let text = |key| remote.get(key).and_then(|v| v.as_str()).map(str::to_owned);
            Some(RemoteTarget {
                name: text("name")?,
                kind: text("kind")?,
                endpoint: text("endpoint"),
            })
        });
        Some(SkillRegistryConfig {
            enabled: get("enabled").and_then(Value::as_bool),
            local_root: Some(local.to_string_lossy().into_owned()),
            remotes: remotes.collect(),
        })
    })
}

/// Why the organization's policy refuses publishing, as its files say at the moment of the publish.
fn publish_policy(sources: PolicySources) -> PublishPolicy {
    Arc::new(move || {
        let loaded = load_policy(&sources);
        let asked = match &loaded.policy {
            Policy::Unusable { .. } => PolicyFile::Damaged,
            policy => {
                PolicyFile::SkillRegistry(policy.config().and_then(|c| c.get(&["skillRegistry"])))
            }
        };
        publish_refusal(asked).map(str::to_owned)
    })
}

/// The trusted registry keys: `inline`, the variable that holds them, else the keys in `file`.
fn keys(inline: Option<String>, file: PathBuf) -> Arc<dyn Fn() -> Vec<TrustedKey> + Send + Sync> {
    Arc::new(move || match &inline {
        Some(json) => trusted_keys(json),
        None => {
            std::fs::read_to_string(&file).map_or_else(|_| Vec::new(), |json| trusted_keys(&json))
        }
    })
}
