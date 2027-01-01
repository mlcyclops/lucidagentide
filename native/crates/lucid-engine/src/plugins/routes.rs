// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `plugins`: install, start, stop and remove `.lplugin` packages, as their handlers in `desktop/dev.ts`
//! do. Agent Worlds stay in that engine (ADR-R010). The packages are `lucid_skills::plugins`, the running ones [`PluginRuntime`]. The TypeScript
//! engine is told what of the running ones its agent needs (`/internal/plugins/state`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hyper::StatusCode;
use lucid_base::scanner_sidecar::GateDecision;
use lucid_cli::repo::resolve_omp;
use lucid_skills::host::{Block, SkillsHost as _};
use lucid_skills::plugins::install::{
    Confirm, Data, Failed, InstallResult, Installer, Places, addons_dir, inspect_reply,
    read_offered_addons,
};
use lucid_skills::plugins::restore::Healer;
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::{Notify, watch};
use tokio::task::JoinHandle;

use super::host::Host;
use super::runtime::{PluginRuntime, RuntimeDeps, StopBy};
use super::spokes;
use crate::engine::EngineState;
use crate::internal::InternalCalls;
use crate::local::{Asked, Local, Outcome, body_json, js_string};
use crate::log::log;
use crate::owners::OwnerTable;
use crate::skills::{RequestHost, SkillsHost};

/// Whether the reply to an install says if the package was signed (the handlers differ).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Told {
    Version,
    Signed,
}

/// What the group is given at the start.
#[derive(Clone)]
#[expect(clippy::exhaustive_structs, reason = "built by the engine's main")]
pub struct Config {
    /// The user's home folder.
    pub home: PathBuf,
    /// The checkout or install folder of the TypeScript engine.
    pub folder: PathBuf,
    /// The environment of the TypeScript engine.
    pub env: HashMap<String, String>,
    /// The front door's public port, whose origin the hub's panel is opened for.
    pub port: u16,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("folder", &self.folder)
            .finish_non_exhaustive()
    }
}

/// The plugins of one user.
pub struct Plugins {
    runtime: PluginRuntime,
    healer: Healer,
    installer: Installer,
    addons: PathBuf,
    /// The security gate of installs and of what a spoke wrote.
    gate: Arc<SkillsHost>,
    port: u16,
    calls: InternalCalls,
    /// The running set changed: the engine is to be told.
    changed: Arc<Notify>,
    /// The repair and start at launch, while they may still run: its sender gives the starts up.
    startup: tokio::sync::Mutex<Option<(watch::Sender<bool>, JoinHandle<()>)>>,
}

impl std::fmt::Debug for Plugins {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Plugins").finish_non_exhaustive()
    }
}

impl Plugins {
    /// Nothing is read or started before a request or [`Plugins::run`].
    #[must_use]
    pub fn new(config: Config, calls: InternalCalls) -> Self {
        let Config {
            home,
            folder,
            env,
            port,
        } = config;
        let desktop = folder.join("desktop");
        let resources = env
            .get("LUCID_RESOURCES")
            .filter(|v| !v.is_empty())
            .map_or_else(|| desktop.clone(), |v| folder.join(v));
        let addons = addons_dir(&env, &resources);
        let gate = Arc::new(SkillsHost::new(
            env.clone(),
            &folder,
            home.join(".omp").join("lucid-events.ndjson"),
            calls.clone(),
        ));
        let changed = Arc::new(Notify::new());
        let mut deps = RuntimeDeps::new(env.clone(), home.clone(), desktop);
        let (omp_env, repo, user) = (env.clone(), folder, home.clone());
        deps.agent_bin = Box::new(move || {
            resolve_omp(&omp_env, &repo.to_string_lossy(), &user.to_string_lossy())
                .unwrap_or_default()
        });
        let notify = Arc::clone(&changed);
        deps.on_mcp_change = Box::new(move || notify.notify_one());
        let recorder = Arc::clone(&gate);
        deps.record = Box::new(move |block| {
            let recorder = Arc::clone(&recorder);
            // The recording waits on the TypeScript engine, which no task of the runtime may do.
            tokio::task::spawn_blocking(move || RequestHost::new(recorder).record_block(&block));
        });
        let runtime = PluginRuntime::new(deps);
        let installer = Installer::new(
            Places::from_env(env, &home),
            Arc::new(Host {
                gate: Arc::clone(&gate),
                runtime: runtime.clone(),
            }),
        );
        let healer = Healer::new(
            installer.clone(),
            Arc::new(|line: &str| log(format_args!("{line}"))),
        );
        Self {
            runtime,
            healer,
            installer,
            addons,
            gate,
            port,
            calls,
            changed,
            startup: tokio::sync::Mutex::default(),
        }
    }

    /// The running plugins.
    #[must_use]
    pub fn runtime(&self) -> PluginRuntime {
        self.runtime.clone()
    }

    /// What the TypeScript engine is told.
    fn state(&self) -> Value {
        let mcp: Vec<Value> = self
            .runtime
            .mcp_servers()
            .into_iter()
            .map(|s| {
                let env: Vec<Value> = s
                    .env
                    .iter()
                    .map(|e| json!({ "name": e.name, "value": e.value }))
                    .collect();
                json!({ "name": s.name, "command": s.command, "args": s.args, "env": env })
            })
            .collect();
        json!({ "mcp": mcp })
    }

    async fn tell(&self) {
        if let Err(e) = self.calls.plugin_state(&self.state()).await {
            log(format_args!(
                "[plugins] the engine was not told what runs: {e}"
            ));
        }
    }

    /// Runs the plugins while `ours` says the group is this program's: heals and starts them once the engine is up,
    /// stops them when the group goes back, and keeps the engine told. Never returns.
    pub(crate) async fn run(
        self: Arc<Self>,
        mut owners: watch::Receiver<OwnerTable>,
        mut engine: watch::Receiver<EngineState>,
    ) {
        let mut active = false;
        loop {
            let up = matches!(*engine.borrow_and_update(), EngineState::Up(_));
            if !owners.borrow_and_update().is_ours("plugins") {
                if std::mem::take(&mut active) {
                    self.hand_back().await;
                }
            } else if up && !active {
                active = true;
                let mut startup = self.startup.lock().await;
                // Asked under the lock: a hand back of meanwhile finds either this task or none to come.
                if owners.borrow().is_ours("plugins") {
                    let (give_up, asked) = watch::channel(false);
                    let task = tokio::spawn(Arc::clone(&self).start_up(asked));
                    *startup = Some((give_up, task));
                }
            } else if up {
                // An engine that started again knows of nothing that runs.
                self.tell().await;
            }
            tokio::select! {
                changed = engine.changed() => if changed.is_err() { return },
                changed = owners.changed() => if changed.is_err() { return },
                () = self.changed.notified() => if active && up { self.tell().await },
            }
        }
    }

    /// Restores what a glitch damaged, then starts what was left running, until `given_up`.
    async fn start_up(self: Arc<Self>, mut given_up: watch::Receiver<bool>) {
        let healer = self.healer.clone();
        // A repair under way is not broken off: it writes packages.
        let _ = tokio::task::spawn_blocking(move || healer.startup()).await;
        tokio::select! {
            biased;
            _ = given_up.wait_for(|up| *up) => {}
            outcomes = self.runtime.autostart() => {
                for outcome in outcomes {
                    log(format_args!("[plugins] autostart: {outcome:?}"));
                }
                self.changed.notify_one();
            }
        }
    }

    /// The group is another engine's: nothing of this program writes or runs a plugin once this has returned.
    pub async fn hand_back(&self) {
        // Held to the end: who asks meanwhile waits for the same end.
        let mut startup = self.startup.lock().await;
        if let Some((give_up, task)) = startup.take() {
            let _ = give_up.send(true);
            let _ = task.await;
        }
        self.runtime.stop_all().await;
    }

    fn block_on<T>(call: impl Future<Output = T>) -> T {
        Handle::current().block_on(call)
    }

    fn installed(result: &InstallResult, told: Told) -> Outcome {
        Outcome::data(&match result {
            Ok(done) if told == Told::Signed => {
                json!({ "ok": true, "id": done.id, "version": done.version, "signed": done.signed })
            }
            Ok(done) => json!({ "ok": true, "id": done.id, "version": done.version }),
            Err(failed) => Failed::reply(failed),
        })
    }

    fn done(result: Result<(), String>) -> Value {
        match result {
            Ok(()) => json!({ "ok": true }),
            Err(error) => json!({ "ok": false, "error": error }),
        }
    }

    fn list(&self) -> Outcome {
        let offered: Vec<Value> = read_offered_addons(&self.addons)
            .into_iter()
            .map(|a| json!({ "id": a.id, "version": a.version }))
            .collect();
        Outcome::data(&json!({ "plugins": self.runtime.list(), "offered": offered }))
    }

    fn start(&self, id: &str) -> Outcome {
        let data = match Self::block_on(self.runtime.start(id)) {
            // The hub's panel opens only with a secret that it mints for this engine.
            Ok(_) if id == spokes::PLUGIN => {
                let origin = format!("http://127.0.0.1:{}", self.port);
                spokes::panel_url(&self.around(), &origin)
            }
            Ok(url) => json!({ "ok": true, "url": url }),
            Err(error) => json!({ "ok": false, "error": error }),
        };
        self.changed.notify_one();
        Outcome::data(&data)
    }

    fn around(&self) -> Around<'_> {
        Around {
            runtime: &self.runtime,
            host: RequestHost::new(Arc::clone(&self.gate)),
        }
    }

    fn uninstall(&self, id: &str, data: Data) -> Value {
        let installer = self.installer.clone();
        let named = id.to_owned();
        let removed = Self::block_on(
            self.runtime
                .uninstall(id, move || installer.uninstall(&named, data)),
        );
        self.changed.notify_one();
        Self::done(removed)
    }

    fn post(&self, path: &str, body: &[u8]) -> Outcome {
        let body = match body_json(body) {
            Ok(body) => body,
            Err(outcome) => return outcome,
        };
        let text = |name: &str| js_string(body.get(name));
        let id = text("id");
        match path {
            "/api/plugins/restore" => {
                let only = body["id"].as_str().filter(|id| !id.is_empty());
                let view = self.healer.restore(only);
                self.changed.notify_one();
                Outcome::data(&view.reply())
            }
            "/api/plugins/install-from-url" => Self::installed(
                &self
                    .installer
                    .install_from_url(&text("url"), &text("expectId")),
                Told::Version,
            ),
            "/api/plugins/inspect-file" => Outcome::data(&inspect_reply(
                &self.installer.inspect_file(Path::new(&text("path"))),
            )),
            "/api/plugins/install-file" => {
                let confirm = Confirm {
                    sha256: text("sha256"),
                    accept_unsigned: body["acceptUnsigned"] == true,
                    offered_id: None,
                };
                let path = text("path");
                Self::installed(
                    &self.installer.install_file(Path::new(&path), &confirm),
                    Told::Signed,
                )
            }
            "/api/plugins/install-offered" => Self::installed(
                &self.installer.install_offered(&id, &self.addons),
                Told::Signed,
            ),
            "/api/plugins/start" => self.start(&id),
            "/api/plugins/stop" => {
                let stopped = Self::block_on(self.runtime.stop(&id, StopBy::User));
                self.changed.notify_one();
                Outcome::data(&Self::done(stopped))
            }
            "/api/plugins/uninstall" => {
                let data = if body["keepData"] == false {
                    Data::Remove
                } else {
                    Data::Keep
                };
                Outcome::data(&self.uninstall(&id, data))
            }
            _ => not_found(),
        }
    }
}

/// What the remote-spokes routes of one request need.
struct Around<'a> {
    runtime: &'a PluginRuntime,
    host: RequestHost,
}

impl spokes::Around for Around<'_> {
    fn endpoint(&self) -> Option<(String, String)> {
        self.runtime.host_endpoint(spokes::PLUGIN)
    }

    fn installed(&self) -> bool {
        self.runtime.list().iter().any(|p| p.id == spokes::PLUGIN)
    }

    fn scan(&self, text: &str) -> GateDecision {
        self.host.engine().decide(text)
    }

    fn record(&self, block: &Block) {
        self.host.record_block(block);
    }
}

fn not_found() -> Outcome {
    Outcome::Raw {
        status: StatusCode::NOT_FOUND,
        headers: Vec::new(),
        body: None,
    }
}

impl Local for Plugins {
    fn group(&self) -> &'static str {
        "plugins"
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        match (asked.method, asked.path) {
            (_, path) if path.starts_with("/api/remote-spokes") => {
                spokes::answer(&self.around(), asked, body)
            }
            ("GET", "/api/plugins") => self.list(),
            ("GET", "/api/plugins/license") => {
                let id = asked.param("id").unwrap_or_default();
                Outcome::data(&match self.installer.license(&id) {
                    Ok(l) => {
                        json!({ "ok": true, "id": l.id, "version": l.version, "text": l.text })
                    }
                    Err(error) => json!({ "ok": false, "error": error }),
                })
            }
            ("GET", "/api/plugins/health") => Outcome::data(&self.healer.health().reply()),
            ("POST", path) => self.post(path, body),
            _ => not_found(),
        }
    }
}
