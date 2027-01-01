// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `plugins`: install, start, stop and remove `.lplugin` packages and Agent Worlds, as their handlers in
//! `desktop/dev.ts` do. The packages are `lucid_skills::plugins`, the running ones [`PluginRuntime`]. The TypeScript
//! engine is told what of the running ones its agent needs (`/internal/plugins/state`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use hyper::StatusCode;
use lucid_cli::repo::resolve_omp;
use lucid_skills::plugins::install::{
    Confirm, Data, Failed, InstallResult, Installer, MAX_DOWNLOAD_BYTES, Places, addons_dir,
    inspect_reply, read_offered_addons,
};
use lucid_skills::plugins::installed::{list_installed_worlds, read_installed};
use lucid_skills::plugins::manifest::Kind;
use lucid_skills::plugins::restore::Healer;
use regex::Regex;
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::{Notify, watch};

use super::host::Host;
use super::runtime::{PluginRuntime, RuntimeDeps, StopBy};
use crate::engine::EngineState;
use crate::internal::{self, InternalCalls};
use crate::local::{Asked, Local, Outcome, body_json, js_string};
use crate::log::log;
use crate::owners::OwnerTable;
use crate::settings_link::SettingsLink;
use crate::skills::SkillsHost;

/// The plugin whose panel the window opens, and whose `/host/*` routes the TypeScript engine calls.
const HUB: &str = "remote-spokes";
/// `ANNOUNCED_MAX` of `desktop/renderer/world_update_keys.ts`.
const ANNOUNCED_MAX: usize = 200;

static ANNOUNCED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[a-z0-9][a-z0-9-]{0,63}@v?[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?$")
        .expect("a fixed pattern")
});

/// `sanitizeAnnounced`: well-formed keys, each once at its last position, the newest [`ANNOUNCED_MAX`].
fn announced(raw: Option<&Value>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let keys = raw.and_then(Value::as_array).into_iter().flatten().rev();
    for key in keys.filter_map(Value::as_str) {
        if out.len() >= ANNOUNCED_MAX {
            break;
        }
        if ANNOUNCED.is_match(key) && !out.iter().any(|k| k == key) {
            out.push(key.to_owned());
        }
    }
    out.reverse();
    out
}

/// Whether the TypeScript engine is asked where the hub's panel opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Panel {
    Closed,
    Open,
}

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
    calls: InternalCalls,
    settings: SettingsLink,
    /// The running set changed: the engine is to be told.
    changed: Arc<Notify>,
}

impl std::fmt::Debug for Plugins {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Plugins").finish_non_exhaustive()
    }
}

impl Plugins {
    /// Nothing is read or started before a request or [`Plugins::run`].
    #[must_use]
    pub fn new(config: Config, calls: InternalCalls, settings: SettingsLink) -> Self {
        let Config { home, folder, env } = config;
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
        let runtime = PluginRuntime::new(deps);
        let installer = Installer::new(
            Places::from_env(env, &home),
            Arc::new(Host {
                gate,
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
            calls,
            settings,
            changed,
        }
    }

    /// The running plugins.
    #[must_use]
    pub fn runtime(&self) -> PluginRuntime {
        self.runtime.clone()
    }

    /// What the TypeScript engine is told.
    fn state(&self, panel: Panel) -> Value {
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
        let hub = self
            .runtime
            .host_endpoint(HUB)
            .map(|(url, token)| json!({ "url": url, "token": token }));
        json!({ "mcp": mcp, "hub": hub, "panel": panel == Panel::Open })
    }

    async fn tell(&self) {
        if let Err(e) = self.calls.plugin_state(&self.state(Panel::Closed)).await {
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
                    self.runtime.stop_all().await;
                }
            } else if up && !active {
                active = true;
                let group = Arc::clone(&self);
                let startup = self.healer.clone();
                tokio::spawn(async move {
                    // Restores what a glitch damaged before anything starts.
                    let _ = tokio::task::spawn_blocking(move || startup.startup()).await;
                    for outcome in group.runtime.autostart().await {
                        log(format_args!("[plugins] autostart: {outcome:?}"));
                    }
                    group.changed.notify_one();
                });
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
            Ok(_) if id == HUB => {
                match Self::block_on(self.calls.plugin_state(&self.state(Panel::Open))) {
                    Ok(panel) => panel.unwrap_or_default(),
                    Err(e) => json!({ "ok": false, "error": internal_words(&e) }),
                }
            }
            Ok(url) => json!({ "ok": true, "url": url }),
            Err(error) => json!({ "ok": false, "error": error }),
        };
        self.changed.notify_one();
        Outcome::data(&data)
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

    fn update_notices(&self, body: Option<&[u8]>) -> Outcome {
        let answer = |keys: Vec<String>| Outcome::data(&json!({ "announced": keys }));
        let Some(body) = body else {
            return match self.settings.values() {
                Ok(values) => answer(announced(values.get("worldUpdatesAnnounced"))),
                Err(e) => Outcome::failed(&e),
            };
        };
        let posted = match body_json(body) {
            Ok(posted) => posted,
            Err(outcome) => return outcome,
        };
        let keys = announced(posted.get("announced"));
        let stored = keys.clone();
        let saved = Self::block_on(self.settings.change(move |values| {
            values.insert("worldUpdatesAnnounced".to_owned(), stored.into());
        }));
        match saved {
            Ok(()) => answer(keys),
            Err(e) => Outcome::json(&json!({ "ok": false, "error": e.to_string() })),
        }
    }

    fn import_world(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        // A name that is no text after decoding is refused as not a `.zip`.
        let filename = asked
            .filename
            .and_then(lucid_workspace::decode_uri_component)
            .unwrap_or_default();
        Outcome::json(
            &match self.installer.install_world_bytes(body, &filename, None) {
                Ok(world) => json!({ "ok": true, "data": { "world": world } }),
                Err(failed) => json!({ "ok": false, "error": failed.reason }),
            },
        )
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
            "/api/worlds/uninstall" => {
                let world = read_installed(&self.installer.places.plugins_root, &id)
                    .is_some_and(|p| p.manifest.kind == Kind::World);
                Outcome::data(&if world {
                    self.uninstall(&id, Data::Remove)
                } else {
                    json!({ "ok": false, "error": "that world is not installed" })
                })
            }
            _ => not_found(),
        }
    }
}

fn internal_words(e: &internal::CallError) -> String {
    log(format_args!("[plugins] the hub's panel: {e}"));
    "The Remote Agents panel could not be opened; try again.".to_owned()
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

    fn body_max(&self, asked: &Asked<'_>) -> Option<(u64, Outcome)> {
        (asked.path == "/api/worlds/import").then(|| {
            let error = "that world package is over the size limit";
            (
                MAX_DOWNLOAD_BYTES,
                Outcome::json(&json!({ "ok": false, "error": error })),
            )
        })
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        match (asked.method, asked.path) {
            (method, "/api/worlds/update-notices") => {
                self.update_notices((method == "POST").then_some(body))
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
            ("GET", "/api/worlds") => {
                let worlds = list_installed_worlds(&self.installer.places.plugins_root);
                Outcome::data(&json!({ "worlds": worlds }))
            }
            ("POST", "/api/worlds/import") => self.import_world(asked, body),
            ("POST", path) => self.post(path, body),
            _ => not_found(),
        }
    }
}
