// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid job wake <jobId> [--trigger <name>]`: the one command an OS task runs (port of
//! `harness/launcher/job_cli.ts`, and of `attachOrSpawnEngine` in `harness/launcher/hub_tui.ts`).
//!
//! It never starts omp. It finds a verified engine, starts LUCID's own headless engine when none answers
//! (on the usual port, and when that is taken and no engine of the user's holds it, on a free one),
//! and asks it to wake the job with `POST /api/jobs/<id>/wake`. The engine decides. This process carries
//! the job's id, the trigger's name and the job's wake nonce, which it reads from the user's own job
//! store and never from the arguments (any local user can read those). An engine this command started is
//! stopped again once no job runs or waits for a busy lane, and never when a desktop window has attached
//! to it meanwhile.
//!
//! Exit codes: 0 woken, 2 usage, 3 refused, 1 no engine. Standard output holds JSON lines.

use std::collections::HashMap;
use std::fmt;
use std::io::{self, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lucid_base::open_files::give_back;
use lucid_base::repo_root::join_path;
use lucid_models::engine_discovery::{EngineDiscovery, discovery_dir, prepare_discovery_dir};
use lucid_models::engine_launch::{EngineSpawn, EngineSpawnOpts, resolve_engine_spawn};
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};

use crate::attach::{
    Found, NotUp, START_WAIT, Whose, await_engine, end_child, find_engine, first_engine,
};
use crate::data_root::{engine_root_on_disk, host_platform, token_dirs};
use crate::loopback::{Reply, Request, encode_component, send};
use crate::repo::{Env, bun_and_origin};

/// The usage, written to stderr with exit code 2.
pub const HELP: &str = concat!(
    "usage: lucid job wake <jobId> [--trigger <name>]\n",
    "  Wake an ARMED scheduled job: finds or starts the LUCID engine and asks it to fire the job. Only a job the user armed,\n",
    "  presenting the nonce minted when it was armed (read from your own job store), inside its schedule window, runs;\n",
    "  anything else is refused and audited.\n",
);

/// The header that keeps these calls from counting as a desktop window, and its value.
pub(crate) const CLIENT: (&str, &str) = ("x-lucid-client", "job-wake");

/// How a started engine ends when its port is taken, or when another wake's engine has the data folder
/// (`ENGINE_EXIT_PORT_BUSY`, `desktop/engine_boot.ts`).
const PORT_BUSY: i32 = 48;

/// How long after a first try ended with [`PORT_BUSY`] an engine is looked for: one publishes right
/// after it has bound its port.
const BOUND_TO_PUBLISHED: Duration = Duration::from_secs(3);

/// The most a started engine is kept up, counted from when this command starts to watch it: the caps
/// and the ids of the jobs are the engine's word.
const KEEP_UP_CEILING_MS: f64 = (24.0 * 60.0 + 5.0) * 60_000.0;

/// How long an engine has to exit after it was asked to.
pub const SHUTDOWN_GRACE: Duration = Duration::from_secs(10);

/// The arguments of `job wake`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WakeArgs {
    /// The job.
    pub id: String,
    /// What woke it; `manual` when not named.
    pub trigger: String,
}

/// Read the arguments after `job`. `None` is a usage error.
pub fn parse_argv<S: AsRef<str>>(argv: &[S]) -> Option<WakeArgs> {
    let mut rest = argv.iter().map(AsRef::as_ref);
    let id = match (rest.next(), rest.next()) {
        (Some("wake"), Some(id)) if !id.is_empty() && !id.starts_with('-') => id,
        _ => return None,
    };
    let mut trigger = "manual";
    while let Some(flag) = rest.next() {
        match (flag, rest.next()) {
            ("--trigger", Some(name)) => trigger = name,
            _ => return None,
        }
    }
    Some(WakeArgs {
        id: id.to_owned(),
        trigger: trigger.to_owned(),
    })
}

/// The command that starts an engine, and the folder it starts in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnPlan {
    /// The program and its arguments.
    pub spawn: EngineSpawn,
    /// The repo root.
    pub cwd: String,
    /// The program is one the install brings: `bin/lucid-engine`, or the Bun beside the repo.
    pub shipped: bool,
}

/// Where this program runs from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Install {
    /// It lies in `<repo>/bin` of an install.
    Packaged,
    /// It was built in a checkout.
    Checkout,
}

/// What this program starts when no engine answers: `<repo>/bin/lucid-engine` when the program is
/// installed and the file is there, else `bun run desktop/dev.ts`. `None` without either: this program
/// is not an engine and never starts itself as one.
pub fn engine_spawn(
    repo: &str,
    install: Install,
    bun: Option<&str>,
    exists: &dyn Fn(&str) -> bool,
    platform: &str,
) -> Option<SpawnPlan> {
    let spawn = resolve_engine_spawn(&EngineSpawnOpts {
        packaged: install == Install::Packaged,
        repo_root: repo,
        bun: bun.unwrap_or_default(),
        exists,
        platform,
    });
    (spawn.compiled || bun.is_some()).then(|| SpawnPlan {
        shipped: spawn.compiled,
        spawn,
        cwd: repo.to_owned(),
    })
}

/// [`engine_spawn`] on this machine. The program is installed when it lies in `<repo>/bin`; a build
/// run from a checkout does not. Bun is the one `repo::launcher_bun` finds; the plan says whether an
/// install brings it.
pub fn engine_spawn_here(env: &Env, repo: &str) -> Option<SpawnPlan> {
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    let bin = real(Path::new(&join_path(&[repo, "bin"])));
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| real(&exe)?.parent().map(Path::to_path_buf));
    let install = if bin.is_some() && beside == bin {
        Install::Packaged
    } else {
        Install::Checkout
    };
    let found = bun_and_origin(env, repo).ok();
    let bun = found.as_ref().map(|(bun, _)| bun.as_str());
    let exists = |p: &str| Path::new(p).exists();
    let mut plan = engine_spawn(repo, install, bun, &exists, host_platform())?;
    // From a checkout the TypeScript never starts its engine on the runtime beside the repo.
    plan.shipped |= install == Install::Packaged && found.is_some_and(|(_, bundled)| bundled);
    Some(plan)
}

/// The environment of an engine a wake starts: marked, so its shutdown route accepts the wake, and
/// rooted at the desktop app's data root, so clients find it as the app's engine and it reads the app's
/// settings. The port stays the caller's.
pub fn spawn_env(env: &Env, data_root: &str) -> Env {
    let mut env = env.clone();
    env.insert("LUCID_DATA_ROOT".to_owned(), data_root.to_owned());
    env.insert("LUCID_ENGINE_WAKE_SPAWNED".to_owned(), "1".to_owned());
    env
}

/// Where an engine listens and the token that opens its routes.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Engine {
    /// Its port on `127.0.0.1`.
    pub port: u16,
    /// Its UI token.
    pub token: String,
}

impl Engine {
    /// An engine on `port` with `token`.
    pub fn new(port: u16, token: &str) -> Self {
        Self {
            port,
            token: token.to_owned(),
        }
    }
}

impl fmt::Debug for Engine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Engine")
            .field("port", &self.port)
            .field("token", &"<redacted>")
            .finish()
    }
}

/// How a started engine went away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Stopped {
    /// It exited after its shutdown route was called.
    Shutdown,
    /// It did not exit in time and was ended.
    Killed,
}

/// Stop an engine this command started: its authenticated shutdown route first, so the engine stops its
/// lanes itself, and a signal only when it has not exited within `grace`.
pub fn shutdown_engine(engine: &Engine, child: &mut Child, grace: Duration) -> Stopped {
    let _ = send(
        engine.port,
        &Request {
            method: "POST",
            path: "/api/engine/shutdown",
            // The engine's front gate asks `content-type: application/json` of a POST.
            headers: &headers(engine),
            body: None,
            timeout: grace,
        },
    );
    let deadline = Instant::now() + grace;
    loop {
        if !matches!(child.try_wait(), Ok(None)) {
            return Stopped::Shutdown;
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    end_child(child);
    Stopped::Killed
}

/// The engine a wake talks to.
#[expect(
    missing_debug_implementations,
    reason = "holds a closure, which has no Debug"
)]
pub struct WakeEngine<'a> {
    /// The engine.
    pub engine: Engine,
    /// Stops the engine, when this command started it.
    pub stop: Option<Box<dyn FnOnce() + 'a>>,
}

/// A verified engine of any data folder ([`token_dirs`]), else a headless one started from `repo` in the
/// desktop app's data root. `Ok(None)` when none answers and none can be started: none is started without
/// a desktop app's data folder, or while a value that names a data folder has no full path
/// ([`crate::data_root::relative_value`]).
///
/// The started engine first takes the caller's port, where it is the only engine and has the lane holders.
/// When it ends with `PORT_BUSY` and no engine appears within `BOUND_TO_PUBLISHED`, one more is started
/// on a free port, without lane holders; when that one ends the same way, the engine that has the data
/// folder is looked for until [`crate::attach::START_WAIT`] after the first start. An engine this command
/// did not start has no `stop`.
///
/// # Errors
/// Why no engine may be started, as [`find_engine`] says it, or why a started one could not publish its
/// file, naming the folder ([`prepare_discovery_dir`]).
pub fn attach_here(
    env: &Env,
    home: &str,
    repo: &str,
) -> Result<Option<WakeEngine<'static>>, String> {
    let found = |d: EngineDiscovery| Engine {
        port: d.record.port,
        token: d.token,
    };
    if let Some(engine) = first_engine(&token_dirs(env, home), &find_engine)? {
        return Ok(Some(WakeEngine {
            engine: found(engine),
            stop: None,
        }));
    }
    start_here(env, home, repo)
}

/// A verified engine of `dirs` ([`first_engine`]), looked for until `until`: there is no event to wait
/// for.
fn engine_by(dirs: &[String], until: Instant) -> Found {
    loop {
        let found = first_engine(dirs, &find_engine)?;
        if found.is_some() || Instant::now() >= until {
            return Ok(found);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// The headless engine of [`attach_here`], stopped again by its `stop`.
fn start_here(env: &Env, home: &str, repo: &str) -> Result<Option<WakeEngine<'static>>, String> {
    let found = |d: EngineDiscovery| Engine {
        port: d.record.port,
        token: d.token,
    };
    let joined = |d| {
        Some(WakeEngine {
            engine: found(d),
            stop: None,
        })
    };
    let Some(root) = engine_root_on_disk(env, home) else {
        return Ok(None);
    };
    let folder = Path::new(home);
    // One more look, as `attachOrSpawnEngine` takes: another wake may have started an engine meanwhile.
    let look = discovery_dir(Some(&root), folder);
    if let Some(engine) = find_engine(&look.to_string_lossy())? {
        return Ok(joined(engine));
    }
    let Some(plan) = engine_spawn_here(env, repo) else {
        return Ok(None);
    };
    // The engine ends when it cannot publish its file, so none is started where it could not.
    let dir = prepare_discovery_dir(Some(&root), folder).map_err(|e| e.to_string())?;
    let dir = dir.to_string_lossy();
    let mut vars = spawn_env(env, &root);
    let deadline = Instant::now() + START_WAIT;
    for free_port in [false, true] {
        if free_port {
            vars.insert("PORT".to_owned(), "0".to_owned());
            // The lanes stay with the engine that has the usual port, whatever it is.
            vars.insert("LUCID_LANE_HOLDERS".to_owned(), "0".to_owned());
        }
        let Ok(mut child) = give_back(&mut Command::new(&plan.spawn.cmd))
            .args(&plan.spawn.args)
            .current_dir(&plan.cwd)
            .env_clear()
            .envs(&vars)
            // A BUN_OPTIONS from outside is not passed on to a program LUCID starts.
            .env_remove("BUN_OPTIONS")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            return Ok(None);
        };
        let left = deadline.saturating_duration_since(Instant::now());
        match await_engine(&mut child, &dir, Whose::Any, left) {
            Ok(engine) if engine.record.pid == child.id() => {
                let engine = found(engine);
                let started = engine.clone();
                return Ok(Some(WakeEngine {
                    engine,
                    stop: Some(Box::new(move || {
                        shutdown_engine(&started, &mut child, SHUTDOWN_GRACE);
                    })),
                }));
            }
            // Another's engine appeared first: it is joined, and this command's own is not needed.
            Ok(engine) => {
                end_child(&mut child);
                return Ok(joined(engine));
            }
            Err(NotUp::Exited(Some(PORT_BUSY))) => {
                let until = if free_port {
                    deadline
                } else {
                    Instant::now() + BOUND_TO_PUBLISHED
                };
                if let Some(engine) = engine_by(&token_dirs(env, home), until)? {
                    return Ok(joined(engine));
                }
            }
            Err(NotUp::Refused(why)) => {
                end_child(&mut child);
                return Err(why);
            }
            Err(NotUp::Exited(_) | NotUp::TimedOut) => {
                end_child(&mut child);
                return Ok(None);
            }
        }
    }
    Ok(None)
}

/// The members of a JSON object, each still as its text; the last of a repeated name counts.
fn members(object: &RawValue) -> Option<HashMap<String, Box<RawValue>>> {
    lucid_base::json::from_slice(object.get().as_bytes()).ok()
}

/// The wake nonce of job `id` in the job store `file`, as the store holds it. `None` when the store
/// cannot be read or holds no such job or no nonce.
///
/// The store is taken as `JSON.parse` takes it. Only the values looked at are decoded, so a number
/// that cannot be held here does no harm elsewhere; as the nonce it is null, which is what
/// `JSON.stringify` sends for a number past a double.
pub fn wake_nonce(file: &Path, id: &str) -> Option<Value> {
    // Reading the store puts this character where JavaScript keeps half of one, so an id that holds it could
    // name another job. The engine gives no job such an id.
    if id.contains(char::REPLACEMENT_CHARACTER) {
        return None;
    }
    let bytes = std::fs::read(file).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let store: Box<RawValue> = lucid_base::json::from_slice(text.as_bytes()).ok()?;
    let list = if store.get().starts_with('[') {
        store
    } else {
        members(&store)?.remove("jobs")?
    };
    let jobs: Vec<Box<RawValue>> = lucid_base::json::from_slice(list.get().as_bytes()).ok()?;
    let value = |raw: &RawValue| lucid_base::json::parse(raw.get()).unwrap_or(Value::Null);
    let is_text = |v: Option<&Box<RawValue>>| v.is_some_and(|v| v.get().starts_with('"'));
    // What the engine takes for a job: the rest of the store's entries do not count.
    let is_job = |job: &HashMap<String, Box<RawValue>>| {
        ["id", "name", "prompt", "cron"]
            .iter()
            .all(|k| is_text(job.get(*k)))
            && job
                .get("target")
                .and_then(|t| members(t))
                .is_some_and(|t| is_text(t.get("cwd")))
    };
    jobs.iter()
        .filter_map(|j| members(j))
        .filter(is_job)
        .find(|j| j.get("id").is_some_and(|v| value(v).as_str() == Some(id)))?
        .get("wakeNonce")
        .map(|v| value(v))
}

/// The job store: `LUCID_SCHEDULED_JOBS_FILE`, else `<home>/.omp/lucid-scheduled-jobs.json`.
pub fn job_store(env: &Env, home: &str) -> String {
    env.get("LUCID_SCHEDULED_JOBS_FILE")
        .filter(|f| !f.is_empty())
        .cloned()
        .unwrap_or_else(|| join_path(&[home, ".omp", "lucid-scheduled-jobs.json"]))
}

/// What a wake runs on.
#[expect(
    missing_debug_implementations,
    reason = "holds closures, which have no Debug"
)]
pub struct Deps<'a> {
    /// The engine to talk to; `Ok(None)` when there is none, `Err` with why none may be started.
    pub attach: &'a dyn Fn(&Env) -> Result<Option<WakeEngine<'a>>, String>,
    /// The job's wake nonce from the user's job store.
    pub nonce: &'a dyn Fn(&str) -> Option<Value>,
    /// Wait this long.
    pub sleep: &'a dyn Fn(Duration),
    /// The time in milliseconds since 1970.
    pub now: &'a dyn Fn() -> f64,
    /// One line of standard output, without its line end.
    pub out: &'a mut dyn FnMut(&str),
}

/// As JavaScript's `if (v)`.
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

/// Run `lucid job <argv>` and return the exit code.
pub fn run<S: AsRef<str>>(argv: &[S], env: &Env, deps: &mut Deps<'_>, err: &mut dyn Write) -> i32 {
    let Some(job) = parse_argv(argv) else {
        let _ = err.write_all(HELP.as_bytes());
        return 2;
    };
    let nonce = (deps.nonce)(&job.id);
    let Some(mut attached) = attach(env, deps) else {
        return 1;
    };
    let mut reply = post_wake(&attached.engine, &job, nonce.as_ref());
    // A joined engine may have ended meanwhile (another wake stops the one it started): attach once
    // more. The claim on a job keeps a wake that did arrive from running it twice.
    if reply.is_err() && attached.stop.is_none() {
        let Some(next) = attach(env, deps) else {
            return 1;
        };
        attached = next;
        reply = post_wake(&attached.engine, &job, nonce.as_ref());
    }
    let engine = &attached.engine;
    let (code, leave) = match answer(reply, deps) {
        Err(code) => (code, false),
        // This command started the engine: it stays up while a job needs it.
        Ok(fired) if attached.stop.is_some() => match keep_up(engine, &job.id, fired, deps) {
            Ok(leave) => (0, leave),
            Err(error) => {
                (deps.out)(&json!({ "ok": false, "error": error }).to_string());
                (1, false)
            }
        },
        Ok(_) => (0, false),
    };
    if let Some(stop) = attached.stop
        && !leave
    {
        stop();
    }
    code
}

/// The headers of every call. The client header keeps them from counting as a desktop window.
fn headers(engine: &Engine) -> [(&str, &str); 3] {
    [
        ("x-lucid-token", engine.token.as_str()),
        ("content-type", "application/json"),
        CLIENT,
    ]
}

/// The engine of [`Deps::attach`]; `None` after the line that says why there is none.
fn attach<'a>(env: &Env, deps: &mut Deps<'a>) -> Option<WakeEngine<'a>> {
    let why = match (deps.attach)(env) {
        Ok(Some(attached)) => return Some(attached),
        Ok(None) => "none running and starting one failed".to_owned(),
        Err(why) => why,
    };
    let error = format!("no engine: {why}");
    (deps.out)(&json!({ "ok": false, "error": error }).to_string());
    None
}

/// Ask the engine to wake the job.
fn post_wake(engine: &Engine, job: &WakeArgs, nonce: Option<&Value>) -> io::Result<Reply> {
    let mut body = Map::new();
    body.insert("trigger".to_owned(), Value::from(job.trigger.as_str()));
    if let Some(nonce) = nonce {
        body.insert("nonce".to_owned(), nonce.clone());
    }
    send(
        engine.port,
        &Request {
            method: "POST",
            path: &format!("/api/jobs/{}/wake", encode_component(&job.id)),
            headers: &headers(engine),
            body: Some(&Value::Object(body).to_string()),
            // The engine answers once the job has been handed to its lane.
            timeout: Duration::from_secs(300),
        },
    )
}

/// Print the engine's answer to the wake. `Ok` holds when the engine fired the job, if it said so.
///
/// # Errors
/// The exit code: 3 when the engine refused, 1 when it did not answer.
fn answer(reply: io::Result<Reply>, deps: &mut Deps<'_>) -> Result<Option<f64>, i32> {
    // A redirect is not followed, and its body is no answer of the job's.
    let reply = match reply {
        Ok(reply) if !(300..400).contains(&reply.status) => Ok(reply),
        Ok(reply) => Err(format!("HTTP {}", reply.status)),
        Err(e) => Err(e.to_string()),
    };
    let reply = match reply {
        Ok(reply) => reply.json().unwrap_or_else(|| json!({})),
        Err(e) => {
            let error = format!("the engine did not answer: {e}");
            (deps.out)(&json!({ "ok": false, "error": error }).to_string());
            return Err(1);
        }
    };
    (deps.out)(&reply.to_string());
    if !truthy(reply.get("ok")) {
        return Err(3);
    }
    // `fireAt ?? now()`, and a `fireAt` of the wrong type ends the watch: the TypeScript adds it to
    // `now()` as a number at the first look (`now() + (fireAt + 5) * 60_000`) and ends on the result.
    // Only a missing value (or a null) stays as it is.
    match reply.pointer("/data/fireAt") {
        None | Some(Value::Null) => Ok(None),
        Some(at) => at.as_f64().map(Some).ok_or_else(|| {
            (deps.out)(
                &json!({ "ok": false, "error": "the engine's wake reply could not be read" })
                    .to_string(),
            );
            1
        }),
    }
}

/// One look at the job list: `data` of the reply, null when there is no answer. A redirect is none.
///
/// # Errors
/// Why the watch ends in failure: a reply that came and cannot be read here, or a job list on which
/// the TypeScript ends with a `TypeError`.
fn look(engine: &Engine) -> Result<Value, &'static str> {
    const UNREADABLE: &str = "the engine's job list could not be read";
    let request = Request {
        method: "GET",
        path: "/api/jobs",
        headers: &headers(engine),
        body: None,
        timeout: Duration::from_secs(300),
    };
    let reply = match send(engine.port, &request) {
        Ok(reply) => reply,
        Err(e) if e.kind() == io::ErrorKind::InvalidData => return Err(UNREADABLE),
        Err(_) => return Ok(Value::Null),
    };
    // As `res.json()` reads it.
    let text = String::from_utf8_lossy(&reply.body);
    let data = match lucid_base::json::parse(text.strip_prefix('\u{feff}').unwrap_or(&text)) {
        Ok(mut body) => body.get_mut("data").map_or(Value::Null, Value::take),
        Err(lucid_base::json::Error::Unheld(_)) => return Err(UNREADABLE),
        Err(_) => Value::Null,
    };
    let redirect = (300..400).contains(&reply.status);
    // A window that attached is seen before the lists are.
    if !redirect && truthy(data.get("uiAttached")) {
        return Ok(data);
    }
    // The watch reads `running` as a list of texts, `jobs` as a list of objects, each job's `id` as a
    // text and a truthy `maxMinutes` as a number. A value of the wrong type there throws on the
    // TypeScript's `running.has(j.id)` or its arithmetic on a text cap. Only a missing value (or a
    // null) stays as it is; a job's `id` has to be there, or the job would hold nothing.
    let running = match data.get("running") {
        None | Some(Value::Null) => true,
        Some(Value::Array(list)) => list.iter().all(Value::is_string),
        Some(_) => false,
    };
    let jobs = match data.get("jobs") {
        None | Some(Value::Null) => true,
        Some(Value::Array(list)) => list.iter().all(|j| {
            j.is_object()
                && j.get("id").is_some_and(Value::is_string)
                && match j.get("maxMinutes") {
                    None | Some(Value::Null) => true,
                    Some(v) => !truthy(Some(v)) || v.as_f64().is_some(),
                }
        }),
        Some(_) => false,
    };
    if !(running && jobs) {
        return Err(UNREADABLE);
    }
    Ok(if redirect { Value::Null } else { data })
}

/// Keep the started engine up while any job is claimed, running or waiting for a busy lane: a second
/// wake or the scheduler may have started one meanwhile. Each job is bounded by its own cap from when
/// it was first seen (the woken job: from `fired`, when the engine fired it). Returns whether a desktop
/// window attached meanwhile, which owns the engine from then on.
///
/// # Errors
/// As [`look`], and when the wake's `fireAt` is a value this watch cannot add to a time.
fn keep_up(
    engine: &Engine,
    id: &str,
    fire: Option<f64>,
    deps: &mut Deps<'_>,
) -> Result<bool, &'static str> {
    let start = (deps.now)();
    let ceiling = start + KEEP_UP_CEILING_MS;
    let mut deadline = start + 15.0 * 60_000.0;
    let fired = fire.unwrap_or_else(|| (deps.now)());
    let mut first_seen = HashMap::from([(id.to_owned(), fired)]);
    loop {
        (deps.sleep)(Duration::from_secs(5));
        let data = look(engine)?;
        if truthy(data.get("uiAttached")) {
            (deps.out)(
                &json!({ "ok": true, "note": "a LUCID window attached to the engine; it stays running" })
                    .to_string(),
            );
            return Ok(true);
        }
        let list = |key: &str| data.get(key).and_then(Value::as_array);
        let running: Vec<&str> = list("running")
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        // The jobs that still need the engine, each with its cap in minutes when it has one.
        let mut owed: Vec<(&str, Option<f64>)> = list("jobs")
            .into_iter()
            .flatten()
            .filter_map(|j| {
                let id = j.get("id")?.as_str()?;
                let waiting = j.get("lastOutcome").and_then(Value::as_str) == Some("waiting");
                let cap = j.get("maxMinutes").filter(|m| truthy(Some(m)));
                (running.contains(&id) || waiting).then(|| (id, cap.and_then(Value::as_f64)))
            })
            .collect();
        for id in &running {
            if !owed.iter().any(|(owed, _)| owed == id) {
                owed.push((*id, None));
            }
        }
        for (id, cap) in &owed {
            let seen = *first_seen
                .entry((*id).to_owned())
                .or_insert_with(|| (deps.now)());
            if let Some(minutes) = cap {
                deadline = deadline.max(seen + (minutes + 5.0) * 60_000.0);
            }
        }
        if owed.is_empty() || (deps.now)() > deadline.min(ceiling) {
            return Ok(false);
        }
    }
}

/// [`run`] on this machine: the engines of every data folder ([`token_dirs`]), a headless engine
/// started from `repo` when none answers, and the job store under `home`. Lines go to `out`.
pub fn run_here<S: AsRef<str>>(
    argv: &[S],
    env: &Env,
    home: &str,
    repo: &str,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let store = job_store(env, home);
    let mut deps = Deps {
        attach: &|env| attach_here(env, home, repo),
        nonce: &|id| wake_nonce(Path::new(&store), id),
        sleep: &|time| std::thread::sleep(time),
        now: &|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0.0, |t| t.as_secs_f64() * 1000.0)
        },
        out: &mut |line| {
            let _ = writeln!(out, "{line}");
        },
    };
    run(argv, env, &mut deps, err)
}

// The joined paths of these tests are those of Linux and macOS.
#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn wake(id: &str, trigger: &str) -> WakeArgs {
        WakeArgs {
            id: id.to_owned(),
            trigger: trigger.to_owned(),
        }
    }

    #[test]
    fn the_arguments_are_wake_a_job_and_at_most_a_trigger() {
        assert_eq!(
            parse_argv(&["wake", "job_a"]),
            Some(wake("job_a", "manual"))
        );
        assert_eq!(
            parse_argv(&["wake", "job_a", "--trigger", "os-task"]),
            Some(wake("job_a", "os-task"))
        );
        // The last trigger named wins, and a value may look like a flag.
        assert_eq!(
            parse_argv(&["wake", "j", "--trigger", "a", "--trigger", "-b"]),
            Some(wake("j", "-b"))
        );
        for usage in [
            &[][..],
            &["wake"],
            &["wake", ""],
            &["wake", "--trigger"],
            &["wake", "-x"],
            &["list"],
            &["wake", "j", "--trigger"],
            &["wake", "j", "extra"],
            &["wake", "j", "--nonce", "n"],
        ] {
            assert_eq!(parse_argv(usage), None, "{usage:?}");
        }
    }

    // harness/launcher/job_cli.test.ts "engine spawn" and job_cli_accept.test.ts "which engine a wake starts".
    // The TypeScript tells an installed program by its module folder; here the caller says it.
    #[test]
    fn an_installed_program_starts_the_packaged_engine() {
        let repo = "/Applications/LucidAgentIDE.app/Contents/Resources/repo";
        let engine = format!("{repo}/bin/lucid-engine");
        let plan = engine_spawn(repo, Install::Packaged, None, &|p| p == engine, "darwin")
            .expect("a plan");
        assert_eq!(plan.spawn.cmd, engine);
        assert!(plan.spawn.args.is_empty(), "{:?}", plan.spawn.args);
        assert_eq!(plan.cwd, repo);
    }

    #[test]
    fn on_windows_the_packaged_engine_ends_in_exe() {
        let repo = "C:/Program Files/LucidAgentIDE/resources/repo";
        let engine = format!("{repo}/bin/lucid-engine.exe");
        let plan =
            engine_spawn(repo, Install::Packaged, None, &|p| p == engine, "win32").expect("a plan");
        assert_eq!(plan.spawn.cmd, engine);
    }

    #[test]
    fn an_install_without_the_engine_binary_runs_the_bundled_bun_on_the_source() {
        let repo = "/Applications/LUCID.app/Contents/Resources/repo";
        let bun = "/Applications/LUCID.app/Contents/Resources/runtimes/bun";
        let plan = engine_spawn(repo, Install::Packaged, Some(bun), &|p| p == bun, "linux")
            .expect("a plan");
        assert_eq!(plan.spawn.cmd, bun);
        assert_eq!(plan.spawn.args, ["run", "desktop/dev.ts"]);
        assert!(!plan.spawn.compiled, "the source, not the binary");
        assert_eq!(plan.cwd, repo);
    }

    #[test]
    fn a_checkout_runs_bun_on_the_source_even_beside_a_built_engine() {
        let bun = Some("/usr/local/bin/bun");
        let plan =
            engine_spawn("/src", Install::Checkout, bun, &|_| true, "darwin").expect("a plan");
        assert_eq!(plan.spawn.cmd, "/usr/local/bin/bun");
        assert_eq!(plan.spawn.args, ["run", "desktop/dev.ts"]);
        assert_eq!(plan.cwd, "/src");
    }

    #[test]
    fn without_a_packaged_engine_and_without_bun_nothing_is_started() {
        // The TypeScript falls back to the Bun it runs on. This program has none and is no engine.
        let none = |install, exists: &dyn Fn(&str) -> bool| {
            engine_spawn("/repo", install, None, exists, "linux")
        };
        assert_eq!(none(Install::Packaged, &|_| false), None);
        assert_eq!(none(Install::Checkout, &|_| true), None);
    }

    // harness/launcher/job_cli.test.ts "P1".
    #[test]
    fn a_started_engine_is_marked_rooted_at_the_apps_data_root_and_keeps_the_port() {
        let app = "/home/u/.config/lucidagentide-desktop";
        let given = env(&[
            ("HOME", "/h"),
            ("LUCID_ENGINE_WAKE_SPAWNED", "0"),
            ("LUCID_DATA_ROOT", "/home/u/.omp"),
            ("PORT", "5319"),
        ]);
        assert_eq!(
            spawn_env(&given, app),
            env(&[
                ("HOME", "/h"),
                ("LUCID_DATA_ROOT", app),
                ("LUCID_ENGINE_WAKE_SPAWNED", "1"),
                ("PORT", "5319")
            ])
        );
    }

    #[test]
    fn the_nonce_is_read_from_the_job_store_in_both_its_shapes() {
        let dir = std::env::temp_dir().join(format!("lucid-cli-jobs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("folder");
        let file = dir.join("jobs.json");
        let job = |id: &str, nonce: Value| json!({ "id": id, "name": "n", "prompt": "p", "cron": "* * * * *", "target": { "cwd": "/w" }, "wakeNonce": nonce });
        let list = json!([
            // Not a job: the engine does not take it either.
            { "id": "job_a", "wakeNonce": "WRONG" },
            job("job_a", json!("N1")),
            job("job_b", Value::Null),
            { "id": "job_c", "name": "n", "prompt": "p", "cron": "c", "target": { "cwd": "/w" } },
        ]);
        for store in [list.clone(), json!({ "version": 1, "jobs": list })] {
            std::fs::write(&file, store.to_string()).expect("write");
            assert_eq!(wake_nonce(&file, "job_a"), Some(json!("N1")));
            assert_eq!(wake_nonce(&file, "job_b"), Some(Value::Null));
            assert_eq!(wake_nonce(&file, "job_c"), None);
            assert_eq!(wake_nonce(&file, "job_d"), None);
        }
        std::fs::write(&file, "not json").expect("write");
        assert_eq!(wake_nonce(&file, "job_a"), None);
        assert_eq!(wake_nonce(&dir.join("missing.json"), "job_a"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_odd_value_in_one_job_does_not_lose_the_nonce_of_another() {
        let dir = std::env::temp_dir().join(format!("lucid-cli-odd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("folder");
        let file = dir.join("jobs.json");
        let job = |id: &str, name: &str, nonce: &str| {
            format!(
                r#"{{"id":"{id}","name":"{name}","prompt":"p","cron":"c","target":{{"cwd":"/w"}},"wakeNonce":{nonce}}}"#
            )
        };
        let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
        for odd in [
            job("job_b", r"cut \ud83d", r#""N2""#),
            job("job_b", "n", "1e999"),
            job("job_b", "n", &deep),
        ] {
            let store = format!(r#"{{"jobs":[{},{odd}]}}"#, job("job_a", "n", r#""N1""#));
            std::fs::write(&file, store).expect("write");
            assert_eq!(wake_nonce(&file, "job_a"), Some(json!("N1")), "{odd:.80}");
        }
        std::fs::write(&file, format!("[{}]", job("job_b", "n", "1e999"))).expect("write");
        assert_eq!(wake_nonce(&file, "job_b"), Some(Value::Null));
        // JavaScript keeps the half character of a stored id, so the replacement character is another id.
        let half = job(r"job_a\ud800", "n", r#""N1""#);
        for store in [
            format!("[{half}]"),
            format!(r#"{{"\ud800":1,"jobs":[{half}]}}"#),
        ] {
            std::fs::write(&file, &store).expect("write");
            assert_eq!(wake_nonce(&file, "job_a\u{FFFD}"), None, "{store}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    // An engine that published in the chosen folder after the first look is joined, not doubled.
    #[test]
    fn an_engine_already_in_the_chosen_folder_is_joined_before_one_is_started() {
        use std::io::{BufRead as _, BufReader};
        let home = std::env::temp_dir().join(format!("lucid-cli-again-{}", std::process::id()));
        let at = home.to_string_lossy().into_owned();
        // `/usr/bin/true` stands for a Bun whose engine never publishes anything.
        let env = env(&[("HOME", &at), ("LUCID_BUN_BIN", "/usr/bin/true")]);
        let settings = if cfg!(target_os = "macos") {
            "Library/Application Support"
        } else {
            ".config"
        };
        let app = home.join(settings).join("lucidagentide-desktop");
        std::fs::create_dir_all(app).expect("app folder");
        let root = engine_root_on_disk(&env, &at).expect("a root");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback port");
        let port = listener.local_addr().expect("address").port();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut head = BufReader::new(&stream).lines();
                while head.next().is_some_and(|l| l.is_ok_and(|l| !l.is_empty())) {}
                let body = r#"{"ok":true,"nonce":"n1"}"#;
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 X\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        let record = lucid_models::engine_discovery::EngineNonceRecord {
            pid: std::process::id(),
            port,
            nonce: "n1".to_owned(),
            version: "test".to_owned(),
            flavor: "lucid".to_owned(),
            started_at: "2026-01-01T00:00:00.000Z".to_owned(),
        };
        let published = lucid_models::engine_discovery::EngineDiscovery {
            record,
            token: "TOK".to_owned(),
        };
        let folder = prepare_discovery_dir(Some(&root), &home).expect("token folder");
        lucid_models::engine_discovery::write_discovery(
            &lucid_models::engine_discovery::discovery_path(&folder, port),
            &published,
        )
        .expect("published");
        let joined = start_here(&env, &at, &at)
            .expect("no refusal")
            .expect("engine");
        assert_eq!(joined.engine.port, port);
        assert!(joined.stop.is_none(), "an engine was started");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_job_store_is_the_named_file_else_the_one_under_the_omp_folder() {
        assert_eq!(
            job_store(&env(&[]), "/home/u"),
            "/home/u/.omp/lucid-scheduled-jobs.json"
        );
        let named = env(&[("LUCID_SCHEDULED_JOBS_FILE", "/x/jobs.json")]);
        assert_eq!(job_store(&named, "/home/u"), "/x/jobs.json");
    }
}
