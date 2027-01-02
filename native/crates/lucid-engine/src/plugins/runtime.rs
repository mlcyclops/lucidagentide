// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Starts, watches and stops installed plugins: the port of `desktop/plugins/runtime.ts` (ADR-0462, ADR-0546).
//!
//! Three kinds, one lifecycle (installed, starting, running or error): `web` is served on its own loopback origin
//! ([`super::web`]), `server` is a script under the Node-like runtime and `daemon` the package's own program. A
//! process has to answer its health path; a crash later turns it into `error` and takes its MCP server out of the
//! set. A plugin gets a short list of the engine's environment and the contract variables, never the rest.

use std::collections::{BTreeMap, HashMap};
use std::fmt::{self, Write as _};
use std::io::Read;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use lucid_base::leftover_reaper::{ProcessOps as _, QUERY_LIMIT, SystemProcesses};
use lucid_base::version::APP_VERSION;
use lucid_cli::omp_launch::bun_flags;
use lucid_cli::repo::Env;
use lucid_cli::start_folder::{start_folder, start_root};
use lucid_skills::host::Block;
use lucid_skills::mcp::{EnvVar, PluginMcpRegistry, PluginMcpServer};
use lucid_skills::plugins::installed::{
    Installed, Source, installed_files_problem, list_installed, plugin_data_dir, plugin_data_root,
    plugins_root, read_installed,
};
use lucid_skills::plugins::manifest::{Entry, Kind, safe_rel_path};
use tokio::sync::{OnceCell, mpsc, watch};
use tokio::task::JoinSet;

use super::intent::{
    Autostart, AutostartOutcome, RETRY_DELAYS, autostart_plugins, clear_run_intent, is_dev_version,
    read_run_intent_version, read_run_intents, run_intent_dir, set_run_intent,
};
use super::leftovers::{self, TOKEN_ENV};
use super::ports::pick_port;
use super::probe::healthy;
use super::process::{Launch, Tree};
use super::web::{Site, WebServer, web_csp};
use crate::log::log;

/// How long a plugin has to answer its health path.
pub const HEALTH_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a process has after SIGTERM before it is killed.
const GRACE: Duration = Duration::from_secs(3);
/// How long a stop waits for the process to end.
const STOP_WAIT: Duration = Duration::from_secs(5);
/// What is kept of a plugin's output, and what an error quotes of it, in UTF-16 units as in the TypeScript.
const TAIL: usize = 4_000;
const QUOTED: usize = 600;
const LOG_LINE: usize = 500;

const CANCELLED: &str = "stopped before it finished starting";
const STOPPED: &str = "stopped during startup";

/// OS basics a child needs; nothing else of the engine's environment crosses over.
const PASS_ENV: [&str; 30] = [
    "PATH",
    "Path",
    "PATHEXT",
    "SystemRoot",
    "SYSTEMROOT",
    "windir",
    "SystemDrive",
    "COMSPEC",
    "TEMP",
    "TMP",
    "TMPDIR",
    "USERPROFILE",
    "HOME",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "CommonProgramFiles",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "OS",
    "LANG",
    "LC_ALL",
    "TZ",
    "USER",
    "USERNAME",
    "LOGNAME",
];
const PASS_ENV_XDG: [&str; 3] = ["XDG_RUNTIME_DIR", "XDG_CONFIG_HOME", "XDG_DATA_HOME"];
/// `DEV_ONLY_ENV` of `desktop/release_cleanup.ts`: they reach a plugin only under a development build.
const DEV_ONLY_ENV: [&str; 2] = ["LUCID_LICENSE_DEV", "LUCID_LICENSE_DEV_PUB"];

/// What the runtime is given.
pub struct RuntimeDeps {
    /// The engine's environment.
    pub env: Env,
    /// The user's home folder.
    pub home: PathBuf,
    /// The Node runtime for the server kind and `mcp.command: "node"`.
    pub node_exe: Box<dyn Fn() -> Option<PathBuf> + Send + Sync>,
    /// The omp binary the engine runs (`LUCID_AGENT_BIN`), "" when there is none.
    pub agent_bin: Box<dyn Fn() -> String + Send + Sync>,
    /// The MCP set changed: [`PluginRuntime::mcp_servers`] has the new one.
    pub on_mcp_change: Box<dyn Fn() + Send + Sync>,
    /// Records a security event.
    pub record: Box<dyn Fn(Block) + Send + Sync>,
    /// How long a plugin has to answer its health path.
    pub health_timeout: Duration,
    /// This build's version.
    pub app_version: String,
}

impl RuntimeDeps {
    /// The usual ones. The caller sets `agent_bin`, `on_mcp_change` and `record`.
    pub fn new(env: Env, home: PathBuf, desktop_dir: PathBuf) -> Self {
        let node_env = env.clone();
        Self {
            env,
            home,
            node_exe: Box::new(move || resolve_plugin_node(&desktop_dir, &node_env)),
            agent_bin: Box::new(String::new),
            on_mcp_change: Box::new(|| {}),
            record: Box::new(|block| log(format_args!("[plugins] {}", block.reason))),
            health_timeout: HEALTH_TIMEOUT,
            app_version: APP_VERSION.to_owned(),
        }
    }
}

impl fmt::Debug for RuntimeDeps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuntimeDeps")
            .field("home", &self.home)
            .field("app_version", &self.app_version)
            .finish_non_exhaustive()
    }
}

/// A variable of `env`. Windows takes the names in any case.
fn variable<'a>(env: &'a Env, name: &str) -> Option<&'a String> {
    env.get(name).or_else(|| {
        if !cfg!(windows) {
            return None;
        }
        env.iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    })
}

/// Where the Electron binary is: `LUCID_ELECTRON_EXE` (the Rust app names its Bun there), else the development
/// install's `node_modules/electron` in `desktop_dir`. `None`: server plugins cannot start.
pub fn resolve_plugin_node(desktop_dir: &Path, env: &Env) -> Option<PathBuf> {
    let named = variable(env, "LUCID_ELECTRON_EXE").map(|v| v.trim());
    if let Some(exe) = named.filter(|v| !v.is_empty())
        && Path::new(exe).exists()
    {
        return Some(PathBuf::from(exe));
    }
    let package = desktop_dir.join("node_modules").join("electron");
    let relative = std::fs::read_to_string(package.join("path.txt")).ok()?;
    let exe = package.join("dist").join(relative.trim());
    exe.exists().then_some(exe)
}

/// Whether `exe` is a Bun, by its name.
fn is_bun(exe: &Path) -> bool {
    let name = exe
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase());
    name.and_then(|n| n.strip_prefix("bun").map(str::to_owned))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['-', '.']))
}

/// The arguments that run a script with `args` under `exe`. A Bun reads no `bunfig.toml`, `.env` or
/// `tsconfig.json` by itself, as Electron's Node does not.
///
/// # Errors
///
/// LUCID's start folder cannot be made.
pub fn node_args(
    exe: &Path,
    args: Vec<String>,
    env: &Env,
    home: &Path,
) -> Result<Vec<String>, String> {
    if !is_bun(exe) {
        return Ok(args);
    }
    let platform = lucid_cli::sandbox::host_platform();
    let root = start_root(env, &home.to_string_lossy(), platform);
    let start = start_folder(&root).map_err(|e| e.to_string())?;
    Ok(bun_flags(&start).into_iter().chain(args).collect())
}

/// A file of the package, with the separators of this system.
fn in_package(dir: &Path, relative: &str) -> String {
    let mut path = dir.to_path_buf();
    path.extend(relative.split('/'));
    path.to_string_lossy().into_owned()
}

/// The last `units` UTF-16 units of `text`.
fn last_units(text: &str, units: usize) -> &str {
    let mut left = units;
    let start = text
        .char_indices()
        .rev()
        .take_while(|(_, c)| match left.checked_sub(c.len_utf16()) {
            Some(rest) => {
                left = rest;
                true
            }
            None => false,
        })
        .last()
        .map_or(text.len(), |(at, _)| at);
    text.get(start..).unwrap_or_default()
}

/// The first `units` UTF-16 units of `text`.
fn first_units(text: &str, units: usize) -> &str {
    let mut used = 0;
    let end = text
        .char_indices()
        .find(|(_, c)| {
            used += c.len_utf16();
            used > units
        })
        .map_or(text.len(), |(at, _)| at);
    text.get(..end).unwrap_or_default()
}

/// Where a plugin stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS type")]
pub enum PluginState {
    /// Not running.
    Installed,
    /// Answering.
    Running,
    /// Launched, not yet healthy.
    Starting,
    /// It failed.
    Error,
}

/// Who asks for a stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the user or not")]
pub enum StopBy {
    /// The user: the plugin no longer comes back at the next launch.
    User,
    /// The engine itself (a crashed instance, an update's switch, quitting): what the user wants stays.
    Engine,
}

/// One installed plugin with its live state, as `GET /api/plugins` lists it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the TS record")]
pub struct PluginStatus {
    /// Its id.
    pub id: String,
    /// For the user.
    pub name: String,
    /// `MAJOR.MINOR.PATCH`.
    pub version: String,
    /// web, server, daemon or world.
    pub kind: &'static str,
    /// premium or free.
    pub tier: &'static str,
    /// civilian or government.
    pub section: &'static str,
    /// Where it stands.
    pub state: PluginState,
    /// Where it answers, while it runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Why it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The license's name.
    pub license: String,
    /// It offers an MCP server.
    pub has_mcp: bool,
    /// Store or file.
    pub source: Source,
    /// A trusted publisher signed it.
    pub signed: bool,
}

enum Phase {
    Starting,
    Running,
    Error(String),
}

/// What a process start leaves with the runtime.
struct Process {
    /// `None` once it has ended and been reaped.
    tree: Arc<Mutex<Option<Tree>>>,
    pid: u32,
    token: String,
    /// Asks the watching task to end it; dropping it does so too.
    stop: watch::Sender<bool>,
    ended: watch::Receiver<bool>,
}

enum Backend {
    Web(Option<WebServer>),
    Process(Process),
    /// The program could not be started.
    None,
}

struct Instance {
    serial: u64,
    phase: Phase,
    port: u16,
    url: String,
    stopping: bool,
    backend: Backend,
}

type Outcome = Result<String, String>;

struct Starting {
    serial: u64,
    done: watch::Receiver<Option<Outcome>>,
}

#[derive(Default)]
struct State {
    running: BTreeMap<String, Instance>,
    starting: HashMap<String, Starting>,
    /// Bumped by every stop: a start begun before it sees another value and neither launches nor records.
    stops: HashMap<String, u64>,
    mcp: PluginMcpRegistry,
    serial: u64,
}

impl State {
    fn generation(&self, id: &str) -> u64 {
        self.stops.get(id).copied().unwrap_or_default()
    }

    fn next(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }

    fn instance(&mut self, id: &str, serial: u64) -> Option<&mut Instance> {
        self.running.get_mut(id).filter(|r| r.serial == serial)
    }

    fn remove(&mut self, id: &str, serial: u64) {
        if self.running.get(id).is_some_and(|r| r.serial == serial) {
            self.running.remove(id);
        }
    }
}

struct Inner {
    deps: RuntimeDeps,
    root: PathBuf,
    data: PathBuf,
    intents: PathBuf,
    state: Mutex<State>,
    /// One choice of a port at a time: `ports.json` is read and written as a whole.
    ports: tokio::sync::Mutex<()>,
    swept: OnceCell<()>,
}

/// A new secret of one run, which a plugin asks of its host's calls.
fn host_token() -> Result<String, String> {
    let mut secret = [0_u8; 32];
    getrandom::fill(&mut secret).map_err(|e| format!("could not start: {e}"))?;
    Ok(secret.iter().fold(String::new(), |mut hex, byte| {
        // Writing into a String cannot fail.
        let _ = write!(hex, "{byte:02x}");
        hex
    }))
}

/// Makes Electron's binary behave as Node.
fn run_as_node() -> (String, String) {
    ("ELECTRON_RUN_AS_NODE".to_owned(), "1".to_owned())
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The plugins of one engine. Clones are the same runtime; the last one to go ends every plugin.
#[derive(Clone)]
pub struct PluginRuntime(Arc<Inner>);

impl fmt::Debug for PluginRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PluginRuntime")
            .field("deps", &self.0.deps)
            .finish_non_exhaustive()
    }
}

/// Reads a plugin's output into its tail and the log, until every writer has closed the pipe.
fn pump(
    mut pipe: impl Read + Send + 'static,
    id: String,
    output: Arc<Mutex<String>>,
    done: mpsc::Sender<()>,
) {
    let read = move || {
        let _done = done;
        let mut chunk = [0_u8; 8192];
        loop {
            let n = match pipe.read(&mut chunk) {
                Ok(0) => return,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return,
            };
            let text = String::from_utf8_lossy(chunk.get(..n).unwrap_or_default());
            {
                let mut tail = locked(&output);
                tail.push_str(&text);
                let cut = tail.len() - last_units(&tail, TAIL).len();
                tail.drain(..cut);
            }
            for line in text.split('\n') {
                let line = line.strip_suffix('\r').unwrap_or(line);
                if !line.trim().is_empty() {
                    log(format_args!(
                        "[plugin:{id}] {}",
                        first_units(line, LOG_LINE)
                    ));
                }
            }
        }
    };
    // Without a thread the pipe closes, which the plugin sees as a closed output.
    let _ = std::thread::Builder::new()
        .name("plugin-output".to_owned())
        .spawn(read);
}

/// `: <the end of the output>`, or nothing.
fn quoted(output: &Mutex<String>) -> String {
    let tail = locked(output);
    let text = tail.trim();
    if text.is_empty() {
        return String::new();
    }
    format!(": {}", last_units(text, QUOTED))
}

fn try_exit(tree: &Mutex<Option<Tree>>) -> Option<String> {
    match locked(tree).as_mut() {
        Some(tree) => tree.try_exit(),
        None => Some("unknown".to_owned()),
    }
}

/// Ends the tree after an asked-for stop: SIGTERM, then after [`GRACE`] SIGKILL for all that is left. The grace is
/// the whole group's, not only the plugin's own process's: a worker or a database it started may still be saving.
async fn end(tree: &Mutex<Option<Tree>>) {
    if let Some(tree) = locked(tree).as_mut() {
        tree.terminate();
    }
    let kill_at = Instant::now() + GRACE;
    loop {
        let exited = try_exit(tree).is_some();
        if Instant::now() >= kill_at {
            if exited {
                return;
            }
            if let Some(tree) = locked(tree).as_mut() {
                tree.kill();
            }
        } else if exited {
            // A listing that cannot be had proves nothing: the grace runs out.
            let listed =
                tokio::task::spawn_blocking(|| SystemProcesses::new().list(None, QUERY_LIMIT));
            if let Ok(Ok(rows)) = listed.await
                && locked(tree).as_ref().is_none_or(|tree| tree.alone(&rows))
            {
                return;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// What the task that watches one process holds.
struct Watch {
    runtime: Weak<Inner>,
    id: String,
    serial: u64,
    tree: Arc<Mutex<Option<Tree>>>,
    stop: watch::Receiver<bool>,
    ended: watch::Sender<bool>,
    output: Arc<Mutex<String>>,
    /// Closed once the output has been read to its end.
    drained: mpsc::Receiver<()>,
    record: PathBuf,
}

async fn watch_process(mut watch: Watch) {
    let crashed = loop {
        if let Some(why) = try_exit(&watch.tree) {
            break Some(why);
        }
        tokio::select! {
            changed = watch.stop.changed() => {
                // A dropped sender is the runtime going away.
                if changed.is_err() || *watch.stop.borrow() {
                    end(&watch.tree).await;
                    break None;
                }
            }
            () = tokio::time::sleep(Duration::from_millis(100)) => {}
        }
    };
    // What the plugin started goes with it, and then its pid is given back.
    let tree = locked(&watch.tree).take();
    if let Some(mut tree) = tree {
        tree.finish();
    }
    leftovers::forget(&watch.record);
    if let Some(why) = crashed {
        let _ = tokio::time::timeout(Duration::from_secs(1), watch.drained.recv()).await;
        if let Some(inner) = watch.runtime.upgrade() {
            PluginRuntime(inner).crashed(&watch.id, watch.serial, &why, &watch.output);
        }
    }
    let _ = watch.ended.send(true);
}

impl PluginRuntime {
    /// A runtime for the plugins installed under the roots `deps.env` names.
    pub fn new(deps: RuntimeDeps) -> Self {
        let root = plugins_root(&deps.env, &deps.home);
        let data = plugin_data_root(&deps.env, &deps.home);
        Self(Arc::new(Inner {
            intents: run_intent_dir(&data),
            root,
            data,
            deps,
            state: Mutex::default(),
            ports: tokio::sync::Mutex::default(),
            swept: OnceCell::new(),
        }))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        locked(&self.0.state)
    }

    fn mcp_changed(&self) {
        (self.0.deps.on_mcp_change)();
    }

    /// Every installed plugin with its live state.
    pub fn list(&self) -> Vec<PluginStatus> {
        let installed = list_installed(&self.0.root);
        let state = self.state();
        installed
            .into_iter()
            .map(|p| {
                let live = state.running.get(&p.manifest.id);
                let (now, url, error) = match live.map(|r| (&r.phase, &r.url)) {
                    None => (PluginState::Installed, None, None),
                    Some((Phase::Starting, _)) => (PluginState::Starting, None, None),
                    Some((Phase::Running, url)) => (PluginState::Running, Some(url.clone()), None),
                    Some((Phase::Error(e), _)) => (PluginState::Error, None, Some(e.clone())),
                };
                let m = p.manifest;
                PluginStatus {
                    kind: m.kind.as_str(),
                    tier: m.tier.as_str(),
                    section: m.section.as_str(),
                    has_mcp: m.mcp.is_some(),
                    id: m.id,
                    name: m.name,
                    version: m.version,
                    state: now,
                    url,
                    error,
                    license: m.license,
                    source: p.source,
                    signed: p.signed,
                }
            })
            .collect()
    }

    /// Where the engine reaches a running server or daemon plugin's `/host/*` routes, and the token of this
    /// launch that they take.
    pub fn host_endpoint(&self, id: &str) -> Option<(String, String)> {
        let state = self.state();
        let r = state.running.get(id)?;
        match (&r.phase, &r.backend) {
            (Phase::Running, Backend::Process(p)) => {
                Some((format!("http://127.0.0.1:{}", r.port), p.token.clone()))
            }
            _ => None,
        }
    }

    /// The MCP servers of the running plugins, in id order.
    pub fn mcp_servers(&self) -> Vec<PluginMcpServer> {
        self.state().mcp.servers()
    }

    /// Ends what engines that have ended left running. Once per runtime, before the first start.
    async fn swept(&self) {
        let data = self.0.data.clone();
        self.0
            .swept
            .get_or_init(|| async move {
                // A sweep that fails leaves everything as it is.
                let _ = tokio::task::spawn_blocking(move || leftovers::sweep(&data)).await;
            })
            .await;
    }

    /// Starts a plugin, or answers with where it runs. Concurrent calls share one start, which goes on also
    /// when its caller goes away. One that comes up is recorded to run again at the next launch.
    ///
    /// # Errors
    ///
    /// Why it does not run.
    pub async fn start(&self, id: &str) -> Result<String, String> {
        let mut done = {
            let mut state = self.state();
            if let Some(r) = state.running.get(id)
                && matches!(r.phase, Phase::Running)
            {
                return Ok(r.url.clone());
            }
            if let Some(pending) = state.starting.get(id) {
                pending.done.clone()
            } else {
                let generation = state.generation(id);
                let serial = state.next();
                let (tx, done) = watch::channel(None);
                let pending = Starting {
                    serial,
                    done: done.clone(),
                };
                state.starting.insert(id.to_owned(), pending);
                let (runtime, id) = (self.clone(), id.to_owned());
                tokio::spawn(async move {
                    let outcome = runtime.launch(&id, generation, serial).await;
                    let _ = tx.send(Some(outcome));
                });
                done
            }
        };
        let outcome = done.wait_for(Option::is_some).await;
        let outcome = outcome.ok().and_then(|o| o.clone());
        outcome.unwrap_or_else(|| Err("the start of the plugin broke off".to_owned()))
    }

    /// One start, and what follows it: the record for the next launch, or the stop that came meanwhile.
    async fn launch(&self, id: &str, generation: u64, serial: u64) -> Outcome {
        let started = self.do_start(id, generation).await;
        let cancelled = {
            let mut state = self.state();
            let cancelled = state.generation(id) != generation;
            // Under the lock: a user's stop clears the record after this, never before.
            if !cancelled && started.is_ok() {
                set_run_intent(id, &self.0.intents, &self.0.deps.app_version);
            }
            if state.starting.get(id).is_some_and(|s| s.serial == serial) {
                state.starting.remove(id);
            }
            cancelled
        };
        if cancelled {
            if let Ok((_, instance)) = started {
                // A failure to end it shows in the log of the stop that cancelled this.
                let _ = self.stop_instance(id, Some(instance)).await;
            }
            return Err(CANCELLED.to_owned());
        }
        started.map(|(url, _)| url)
    }

    /// Adds the plugin's MCP server. The answer is whether the set changed.
    fn register_mcp(&self, state: &mut State, p: &Installed, port: u16) -> bool {
        let id = &p.manifest.id;
        let Some(server) = self.mcp_server_for(p, port) else {
            if p.manifest.mcp.is_some() {
                log(format_args!(
                    "[plugins] {id}: MCP not registered (its program was not found or cannot start)"
                ));
            }
            return false;
        };
        state.mcp.set(id, server);
        true
    }

    /// The url, and the serial of the instance that answers there.
    async fn do_start(&self, id: &str, generation: u64) -> Result<(String, u64), String> {
        let Some(p) = read_installed(&self.0.root, id) else {
            return Err("that plugin is not installed".to_owned());
        };
        if p.manifest.kind == Kind::World {
            return Err(format!(
                "\"{id}\" is a Lucid Agent World: open it in Visualize, it is not started as a plugin"
            ));
        }
        // A crashed instance: cleared before a fresh start.
        self.stop_instance(id, None).await?;
        self.swept().await;
        let port = {
            let _one = self.0.ports.lock().await;
            pick_port(&self.0.root, id, &self.0.deps.env).await?
        };
        if self.state().generation(id) != generation {
            return Err(CANCELLED.to_owned());
        }
        let data = plugin_data_dir(&self.0.deps.env, &self.0.deps.home, id);
        std::fs::create_dir_all(&data).map_err(|e| format!("could not start: {e}"))?;
        let url = format!("http://localhost:{port}/");
        match &p.manifest.entry {
            Entry::Web { root, index } => {
                let site = Site {
                    package: p.dir.clone(),
                    root: p.dir.join(root),
                    index: index.clone(),
                    csp: web_csp(&p.manifest.csp),
                };
                let serial = self.serve(&p, site, port, &url, generation)?;
                Ok((url, serial))
            }
            Entry::Server { main, health_path } => {
                let Some(node) = (self.0.deps.node_exe)() else {
                    return Err("the Electron runtime for server plugins was not found".to_owned());
                };
                let args = vec![in_package(&p.dir, main)];
                let args = node_args(&node, args, &self.0.deps.env, &self.0.deps.home)
                    .map_err(|e| format!("could not start: {e}"))?;
                self.run(&p, (node, args, true), health_path, port, url, generation)
                    .await
            }
            Entry::Daemon {
                exe,
                args,
                health_path,
            } => {
                let program = PathBuf::from(in_package(&p.dir, exe));
                let command = (program, args.clone(), false);
                self.run(&p, command, health_path, port, url, generation)
                    .await
            }
            Entry::World { .. } => Err("a world is not started".to_owned()),
        }
    }

    /// Brings up the web kind.
    fn serve(
        &self,
        p: &Installed,
        site: Site,
        port: u16,
        url: &str,
        generation: u64,
    ) -> Result<u64, String> {
        let id = &p.manifest.id;
        let (serial, changed) = {
            let mut state = self.state();
            if state.generation(id) != generation {
                return Err(CANCELLED.to_owned());
            }
            let listener = {
                let _one = super::sockets_and_programs();
                TcpListener::bind(("127.0.0.1", port))
            };
            let server = listener
                .and_then(|listener| WebServer::serve(listener, site))
                .map_err(|e| format!("could not serve the plugin: {e}"))?;
            let serial = state.next();
            let instance = Instance {
                serial,
                phase: Phase::Running,
                port,
                url: url.to_owned(),
                stopping: false,
                backend: Backend::Web(Some(server)),
            };
            state.running.insert(id.clone(), instance);
            (serial, self.register_mcp(&mut state, p, port))
        };
        if changed {
            self.mcp_changed();
        }
        Ok(serial)
    }

    /// Launches a server or daemon plugin and waits until it answers its health path.
    async fn run(
        &self,
        p: &Installed,
        (program, args, as_node): (PathBuf, Vec<String>, bool),
        health_path: &str,
        port: u16,
        url: String,
        generation: u64,
    ) -> Result<(String, u64), String> {
        let id = p.manifest.id.as_str();
        let token = host_token()?;
        let mut contract = self.plugin_env(p, port);
        contract.push((TOKEN_ENV.to_owned(), token.clone()));
        if as_node {
            contract.push(run_as_node());
        }
        let launch = Launch {
            program,
            args,
            cwd: p.dir.clone(),
            env: self.child_env(contract),
        };
        let (serial, pid, output) = {
            let mut state = self.state();
            if state.generation(id) != generation {
                return Err(CANCELLED.to_owned());
            }
            let serial = state.next();
            let mut instance = Instance {
                serial,
                phase: Phase::Starting,
                port,
                url: url.clone(),
                stopping: false,
                backend: Backend::None,
            };
            let (tree, pipes) = match Tree::spawn(&launch) {
                Ok(spawned) => spawned,
                Err(e) => {
                    let error = format!("could not start: {e}");
                    log(format_args!("[plugins] {id} {error}"));
                    instance.phase = Phase::Error(error.clone());
                    state.running.insert(id.to_owned(), instance);
                    return Err(error);
                }
            };
            let pid = tree.pid();
            let tree = Arc::new(Mutex::new(Some(tree)));
            let output = Arc::new(Mutex::new(String::new()));
            let (done, drained) = mpsc::channel(1);
            if let Some(pipe) = pipes.stdout {
                pump(pipe, id.to_owned(), Arc::clone(&output), done.clone());
            }
            if let Some(pipe) = pipes.stderr {
                pump(pipe, id.to_owned(), Arc::clone(&output), done);
            }
            let (stop, stopped) = watch::channel(false);
            let (end_tx, ended) = watch::channel(false);
            tokio::spawn(watch_process(Watch {
                runtime: Arc::downgrade(&self.0),
                id: id.to_owned(),
                serial,
                tree: Arc::clone(&tree),
                stop: stopped,
                ended: end_tx,
                output: Arc::clone(&output),
                drained,
                record: leftovers::record_path(&self.0.data, pid),
            }));
            instance.backend = Backend::Process(Process {
                tree,
                pid,
                token: token.clone(),
                stop,
                ended,
            });
            state.running.insert(id.to_owned(), instance);
            (serial, pid, output)
        };
        leftovers::remember(&self.0.data, id, pid, &token);

        let deadline = Instant::now() + self.0.deps.health_timeout;
        while Instant::now() < deadline {
            self.still_starting(id, serial)?;
            if healthy(port, health_path).await {
                let changed = {
                    let mut state = self.state();
                    // It may have ended, or been stopped, while it answered.
                    Self::check(&mut state, id, serial)?.phase = Phase::Running;
                    self.register_mcp(&mut state, p, port)
                };
                if changed {
                    self.mcp_changed();
                }
                return Ok((url, serial));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let tail = quoted(&output);
        // The health answer is the reason to report; a process that does not end is a line in the log.
        if let Err(e) = self.stop_instance(id, Some(serial)).await {
            log(format_args!("[plugins] {id}: {e}"));
        }
        let seconds = (self.0.deps.health_timeout.as_millis() + 500) / 1000;
        Err(format!(
            "no healthy answer from {health_path} within {seconds}s{tail}"
        ))
    }

    /// The instance while its start still goes on, else why it does not.
    fn check<'a>(state: &'a mut State, id: &str, serial: u64) -> Result<&'a mut Instance, String> {
        match state.instance(id, serial) {
            Some(Instance {
                phase: Phase::Error(e),
                ..
            }) => Err(e.clone()),
            Some(r) if !r.stopping => Ok(r),
            _ => Err(STOPPED.to_owned()),
        }
    }

    fn still_starting(&self, id: &str, serial: u64) -> Result<(), String> {
        Self::check(&mut self.state(), id, serial).map(|_| ())
    }

    /// A process ended without being asked to.
    fn crashed(&self, id: &str, serial: u64, why: &str, output: &Mutex<String>) {
        let error = format!("exited ({why}){}", quoted(output));
        let changed = {
            let mut state = self.state();
            let Some(r) = state.instance(id, serial) else {
                return;
            };
            if r.stopping || matches!(r.phase, Phase::Error(_)) {
                return;
            }
            log(format_args!("[plugins] {id} {error}"));
            r.phase = Phase::Error(error);
            state.mcp.remove(id)
        };
        if changed {
            self.mcp_changed();
        }
    }

    /// Stops one plugin: its MCP server goes, its server or process tree ends. Only a stop the user asked for
    /// forgets that it should run at the next launch. A start still under way is cancelled.
    ///
    /// # Errors
    ///
    /// Its process did not end.
    pub async fn stop(&self, id: &str, by: StopBy) -> Result<(), String> {
        {
            let mut state = self.state();
            *state.stops.entry(id.to_owned()).or_default() += 1;
            // The next start begins afresh instead of joining the cancelled one.
            state.starting.remove(id);
            if by == StopBy::User {
                clear_run_intent(id, &self.0.intents);
            }
        }
        self.stop_instance(id, None).await
    }

    /// Ends the live instance of `id` (`only`: that one), without cancelling a start.
    async fn stop_instance(&self, id: &str, only: Option<u64>) -> Result<(), String> {
        let (serial, server, process, changed) = {
            let mut state = self.state();
            let Some(r) = state
                .running
                .get_mut(id)
                .filter(|r| only.is_none_or(|serial| r.serial == serial))
            else {
                return Ok(());
            };
            r.stopping = true;
            let serial = r.serial;
            let (server, process) = match &mut r.backend {
                Backend::Web(server) => (server.take(), None),
                Backend::Process(p) => {
                    // Refused when the watching task is done, which is the wanted end.
                    let _ = p.stop.send(true);
                    (None, Some((p.ended.clone(), p.pid)))
                }
                Backend::None => (None, None),
            };
            (serial, server, process, state.mcp.remove(id))
        };
        if changed {
            self.mcp_changed();
        }
        if let Some(server) = server {
            server.stop().await;
        }
        let mut result = Ok(());
        if let Some((mut ended, pid)) = process {
            let waited = tokio::time::timeout(STOP_WAIT, ended.wait_for(|e| *e)).await;
            if waited.is_err() {
                result = Err(format!(
                    "the plugin process {pid} did not exit after a tree kill"
                ));
            }
        }
        self.state().remove(id, serial);
        result
    }

    /// Removes a plugin: stops it as the user's stop does, then lets `remove` (the installer's uninstall, which
    /// blocks) take the package away.
    ///
    /// # Errors
    ///
    /// It did not stop, or `remove` failed.
    pub async fn uninstall(
        &self,
        id: &str,
        remove: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) -> Result<(), String> {
        self.stop(id, StopBy::User).await?;
        let removed = tokio::task::spawn_blocking(remove).await;
        removed.unwrap_or_else(|e| Err(format!("uninstall failed: {e}")))
    }

    /// Once per launch, after the engine serves: starts every plugin the user left running.
    pub async fn autostart(&self) -> Vec<AutostartOutcome> {
        self.swept().await;
        autostart_plugins(self, &RETRY_DELAYS).await
    }

    /// Stops every plugin, and every start under way. What the user wants running stays recorded.
    pub async fn stop_all(&self) {
        let ids: Vec<String> = {
            let state = self.state();
            let starting = state.starting.keys();
            state.running.keys().chain(starting).cloned().collect()
        };
        let mut stops = JoinSet::new();
        for id in ids {
            let runtime = self.clone();
            stops.spawn(async move {
                if let Err(e) = runtime.stop(&id, StopBy::Engine).await {
                    log(format_args!("[plugins] {id}: {e}"));
                }
            });
        }
        while stops.join_next().await.is_some() {}
    }

    /// The last resort at the end of the engine: waits for nothing and ends every tree.
    pub fn end_all_now(&self) {
        let mut state = self.state();
        let state = &mut *state;
        for id in state.starting.keys().chain(state.running.keys()) {
            *state.stops.entry(id.clone()).or_default() += 1;
        }
        state.starting.clear();
        for (id, r) in std::mem::take(&mut state.running) {
            state.mcp.remove(&id);
            if let Backend::Process(p) = &r.backend
                && let Some(tree) = locked(&p.tree).as_mut()
            {
                tree.kill();
            }
        }
    }

    /// The contract variables of one plugin (also its MCP child's).
    fn plugin_env(&self, p: &Installed, port: u16) -> Vec<(String, String)> {
        let id = &p.manifest.id;
        let data = plugin_data_dir(&self.0.deps.env, &self.0.deps.home, id);
        [
            ("PORT", port.to_string()),
            ("HOST", "127.0.0.1".to_owned()),
            ("LUCID_PLUGIN_ID", id.clone()),
            ("LUCID_PLUGIN_DATA", data.to_string_lossy().into_owned()),
            ("LUCID_PLUGIN_ROOT", p.dir.to_string_lossy().into_owned()),
            ("LUCID_PLUGIN_URL", format!("http://127.0.0.1:{port}")),
            ("LUCID_AGENT_BIN", (self.0.deps.agent_bin)()),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect()
    }

    /// The allowed part of the engine's environment, then `contract`.
    fn child_env(&self, contract: Vec<(String, String)>) -> Vec<(String, String)> {
        let dev = is_dev_version(&self.0.deps.app_version);
        let dev = DEV_ONLY_ENV.iter().filter(|_| dev);
        let keys = PASS_ENV.iter().chain(&PASS_ENV_XDG).chain(dev);
        let mut env: Vec<(String, String)> = keys
            .filter_map(|&k| Some((k.to_owned(), variable(&self.0.deps.env, k)?.clone())))
            .collect();
        env.extend(contract);
        env
    }

    /// The stdio entry for a plugin's `mcp`, its paths resolved against the package.
    pub fn mcp_server_for(&self, p: &Installed, port: u16) -> Option<PluginMcpServer> {
        let mcp = p.manifest.mcp.as_ref()?;
        let as_node = mcp.command == "node";
        let command = if as_node {
            (self.0.deps.node_exe)()?
        } else {
            PathBuf::from(in_package(&p.dir, &mcp.command))
        };
        let listed = |a: &str| safe_rel_path(a) && p.manifest.files.contains_key(a);
        let mut args: Vec<String> = mcp
            .args
            .iter()
            .map(|a| {
                if listed(a) {
                    in_package(&p.dir, a)
                } else {
                    a.clone()
                }
            })
            .collect();
        if as_node {
            args = node_args(&command, args, &self.0.deps.env, &self.0.deps.home)
                .map_err(|e| log(format_args!("[plugins] {}: {e}", p.manifest.id)))
                .ok()?;
        }
        // The same short environment the plugin's own process gets, never its host token.
        let mut contract = self.plugin_env(p, port);
        if as_node {
            contract.push(run_as_node());
        }
        let env = self.child_env(contract);
        Some(PluginMcpServer {
            name: format!("plugin-{}", p.manifest.id),
            command: command.to_string_lossy().into_owned(),
            args,
            env: env
                .into_iter()
                .map(|(name, value)| EnvVar { name, value })
                .collect(),
        })
    }
}

impl Autostart for PluginRuntime {
    fn intents(&self) -> Vec<String> {
        read_run_intents(&self.0.intents)
    }

    fn installed(&self, id: &str) -> bool {
        read_installed(&self.0.root, id).is_some()
    }

    fn app_version(&self) -> &str {
        &self.0.deps.app_version
    }

    fn written_by(&self, id: &str) -> Option<String> {
        read_run_intent_version(id, &self.0.intents)
    }

    async fn integrity_problem(&self, id: &str) -> Option<String> {
        let (root, asked) = (self.0.root.clone(), id.to_owned());
        let checked = tokio::task::spawn_blocking(move || match read_installed(&root, &asked) {
            Some(p) => installed_files_problem(&p),
            None => Some("that plugin is not installed".to_owned()),
        })
        .await;
        // A check that breaks off has proven nothing.
        let problem = checked.unwrap_or_else(|e| Some(format!("the files were not checked: {e}")));
        if let Some(problem) = &problem {
            (self.0.deps.record)(Block {
                tool: "plugin_autostart",
                severity: "high",
                findings: "hash".to_owned(),
                reason: format!("plugin {id} not started at launch: {problem}"),
            });
        }
        problem
    }

    async fn start(&self, id: &str) -> Result<(), String> {
        PluginRuntime::start(self, id).await.map(drop)
    }

    fn forget(&self, id: &str) {
        clear_run_intent(id, &self.0.intents);
    }

    async fn sleep(&self, wait: Duration) {
        tokio::time::sleep(wait).await;
    }

    fn log(&self, line: &str) {
        log(format_args!("{line}"));
    }
}
