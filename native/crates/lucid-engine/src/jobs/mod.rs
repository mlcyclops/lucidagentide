// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `jobs`: `/api/jobs` and its timer, as `desktop/dev.ts` answers and runs them, over
//! [`lucid_jobs::scheduled`]. A job runs on an agent of [the group `fleet`](crate::fleet), so the
//! two change owner together.

mod host;
mod os;

/// Where the TypeScript engine asks this program to move jobs with their folder: it changes an
/// agent's folder, and may not write a list that is not its own.
pub const RETARGET_PATH: &str = "/internal/jobs/retarget";

use std::collections::HashMap;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use lucid_base::processes::pid_alive;
use lucid_jobs::cron::fires_between;
use lucid_jobs::scheduled::arm::{Refusal, Signed, Wake, wake_verdict};
use lucid_jobs::scheduled::scheduler::{Host as _, JOB_TICK, Scheduler};
use lucid_jobs::scheduled::store::{Job, Store, create_job, local, normalize_spec, number};
use lucid_policy::managed_config::{JobsPolicy, managed_jobs_policy};
use lucid_vault::vault_store::VaultStore;
use serde_json::{Map, Value, json};
use tokio::sync::watch;

use self::host::{EngineHost, GROUP, ledger, now_ms};
use crate::chat::launch::Launcher;
use crate::fleet::FleetGroup;
use crate::local::{Asked, Local, Outcome, body_json, js_string};
use crate::log::log;
use crate::owner_switch::Guards;
use crate::owners::OwnerTable;

const LOCKED: &str = "your organization manages scheduled jobs (jobs.lock): they cannot be created, changed or deleted here";
const NO_JOB: &str = "no such job";
const DISABLED: &str = "your organization has turned scheduled jobs off (jobs.enabled is false)";
/// How long after a window's last call it counts as attached.
const UI_ATTACH_TTL_MS: i64 = 120_000;
/// A record of another engine's sessions older than this is not believed.
const LIVE_STALE_MS: i64 = 90_000;

/// What the group reads of the process it runs in.
#[derive(Debug)]
#[expect(clippy::exhaustive_structs, reason = "the caller fills every input")]
pub struct Config {
    /// The Bun the engine runs on, when there is no `bin/lucid` for an OS task to run.
    pub bun: Option<PathBuf>,
    /// The user's home.
    pub home: PathBuf,
    /// The engine's environment.
    pub env: HashMap<String, String>,
    /// The engine was started by the app, which has a window.
    pub has_main: bool,
}

/// The scheduled jobs of one engine.
pub struct JobsGroup {
    scheduler: Scheduler<EngineHost>,
    served: watch::Receiver<OwnerTable>,
    /// When a window last called, in milliseconds; 0 for never.
    ui_seen: Arc<AtomicI64>,
    /// Held over every change a request makes, its OS command included: requests run side by side here, and the
    /// TypeScript engine answers one at a time.
    changing: Mutex<()>,
}

impl std::fmt::Debug for JobsGroup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobsGroup").finish_non_exhaustive()
    }
}

/// Whether another running engine says that it has this session open (`desktop/live_sessions.ts`).
pub(crate) fn listed_elsewhere(home: &Path, session_id: &str) -> bool {
    let folder = home.join(".omp/agent/lucid-live-sessions");
    let Ok(entries) = std::fs::read_dir(folder) else {
        return false;
    };
    let me = i64::from(std::process::id());
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let engine = name
            .to_str()
            .and_then(|n| n.strip_prefix("engine-")?.strip_suffix(".json"))
            .is_some_and(|pid| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()));
        let Some(record) = engine
            .then(|| std::fs::read_to_string(entry.path()).ok())
            .flatten()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            return false;
        };
        let (Some(pid), Some(at), Some(ids)) = (
            record["pid"].as_i64(),
            record["at"].as_i64(),
            record["ids"].as_array(),
        ) else {
            return false;
        };
        let holds = |list: &[Value]| list.iter().any(|id| id.as_str() == Some(session_id));
        pid != me
            && pid_alive(pid)
            && now_ms() - at <= LIVE_STALE_MS
            && holds(ids)
            && !record["stopped"].as_array().is_some_and(|s| holds(s))
    })
}

/// `job_<time>_<six>`, both in base 36.
fn job_id(now: i64) -> Option<String> {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let base36 = |mut n: u64| {
        let mut out = Vec::new();
        loop {
            let digit = usize::try_from(n % 36).unwrap_or(0);
            out.push(char::from(DIGITS.get(digit).copied().unwrap_or(b'0')));
            n /= 36;
            if n == 0 {
                break;
            }
        }
        out.iter().rev().collect::<String>()
    };
    let mut bytes = [0u8; 6];
    getrandom::fill(&mut bytes).ok()?;
    let tail: String = bytes
        .iter()
        .map(|b| char::from(DIGITS.get(usize::from(b % 36)).copied().unwrap_or(b'0')))
        .collect();
    Some(format!(
        "job_{}_{tail}",
        base36(u64::try_from(now).unwrap_or(0))
    ))
}

/// The job as the window sees it: never the wake nonce.
fn public(job: &Job) -> Value {
    let mut job = job.clone();
    job.remove("wakeNonce");
    Value::Object(job.0)
}

fn answer(value: &Value) -> Outcome {
    Outcome::json(value)
}

fn refused(error: &str) -> Outcome {
    answer(&json!({ "ok": false, "error": error }))
}

fn ok(data: &Value) -> Outcome {
    answer(&json!({ "ok": true, "data": data }))
}

/// `jobTargetRepo`: how the sheet shows an agent's repository.
fn repo_name(view: Option<&Value>) -> Option<String> {
    let view = view?.get("repo")?;
    let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    let push = &view["push"];
    text(&push["webUrl"])
        .or_else(|| {
            let owner = text(&push["owner"])?;
            Some(format!("{owner}/{}", text(&push["repo"])?))
        })
        .or_else(|| text(&view["name"]))
}

impl JobsGroup {
    /// The jobs of this user, run on the agents of `fleet`.
    pub fn new(
        config: Config,
        fleet: Arc<FleetGroup>,
        launcher: Arc<Launcher>,
        vault: Arc<VaultStore>,
        served: watch::Receiver<OwnerTable>,
        guards: Guards,
        ui_seen: Arc<AtomicI64>,
    ) -> Arc<Self> {
        let flag = |name: &str| config.env.get(name).is_some_and(|v| v == "1");
        let cli_spawned =
            (flag("LUCID_CLI_SPAWNED") || flag("LUCID_TUI_SPAWNED")) && !config.has_main;
        let host = EngineHost {
            bun: config.bun,
            home: config.home,
            env: config.env,
            fleet,
            launcher,
            vault,
            served: served.clone(),
            guards,
            cli_spawned,
            key: Mutex::new(None),
        };
        let store = Store::new(host.jobs_file());
        Arc::new(Self {
            scheduler: Scheduler::new(store, host),
            served,
            ui_seen,
            changing: Mutex::new(()),
        })
    }

    /// The timer. Each time the group becomes this engine's, the list is first brought in line
    /// with its OS tasks; then it is looked at every 30 seconds. Runs for as long as the program.
    pub fn start(self: &Arc<Self>) {
        let jobs = Arc::clone(self);
        let started = thread::Builder::new()
            .name("job timer".into())
            .spawn(move || {
                let mut mine = false;
                loop {
                    // A first look soon after the start, then at each change and tick.
                    let wait = if mine {
                        JOB_TICK
                    } else {
                        Duration::from_secs(1)
                    };
                    thread::sleep(wait);
                    let owned = jobs.served.borrow().is_ours(GROUP);
                    if !owned {
                        mine = false;
                        continue;
                    }
                    if !mine {
                        jobs.reconcile_at_start();
                        mine = true;
                    } else if !jobs.host().cli_spawned {
                        // A panic in one look has said so itself and marked nothing; the next look still comes.
                        let _ = panic::catch_unwind(AssertUnwindSafe(|| jobs.scheduler.tick()));
                    }
                }
            });
        if let Err(e) = started {
            log(format_args!("jobs: no scheduled job will run: {e}"));
        }
    }

    /// The jobs with a run on.
    #[must_use]
    pub fn running(&self) -> Vec<String> {
        self.scheduler.running()
    }

    fn host(&self) -> &EngineHost {
        self.scheduler.host()
    }

    fn jobs(&self) -> Vec<Job> {
        self.scheduler.store().load()
    }

    fn find(&self, id: &str) -> Option<Job> {
        self.jobs().into_iter().find(|j| j.id() == id)
    }

    fn policy(&self) -> JobsPolicy {
        let policy = self.host().launcher.policy();
        managed_jobs_policy(policy.policy.config())
    }

    /// Why arming this job is refused by managed policy.
    fn arm_refusal(&self, id: &str) -> Option<String> {
        let policy = self.policy();
        if !policy.enabled {
            return Some(DISABLED.to_owned());
        }
        let max = policy.max_armed?;
        let armed = self
            .jobs()
            .iter()
            .filter(|j| j.armed() && j.id() != id)
            .count();
        (u64::try_from(armed).unwrap_or(u64::MAX) >= max)
            .then(|| format!("your organization allows at most {max} armed jobs"))
    }

    fn arm(&self, job: &Job) -> Result<Job, Outcome> {
        let key = self.host().arm_key().map_err(|e| Outcome::failed(&e))?;
        key.arm(job)
            .ok_or_else(|| Outcome::failed(&"no random bytes"))
    }

    fn list(&self) -> Outcome {
        let now = now_ms();
        let jobs = self.jobs();
        let runs = |j: &Job| j.armed() && j.suspended().is_none();
        let mut upcoming: Vec<(i64, Value)> = Vec::new();
        let listed: Vec<Value> = jobs
            .iter()
            .map(|job| {
                #[expect(clippy::cast_precision_loss, clippy::as_conversions, reason = "ms")]
                let (next, from, to) = (
                    runs(job).then(|| job.next_fire_at(now as f64)).flatten(),
                    local(now as f64),
                    local((now + 7 * 86_400_000) as f64),
                );
                if runs(job)
                    && let (Some(from), Some(to)) = (from, to)
                {
                    let cwd = job.target("cwd").unwrap_or_default();
                    let repo = job.target("repo").map_or_else(
                        || {
                            cwd.split(['\\', '/'])
                                .rfind(|p| !p.is_empty())
                                .unwrap_or("")
                                .to_owned()
                        },
                        str::to_owned,
                    );
                    for at in fires_between(job.text("cron"), &from, &to, 64) {
                        let at = at.timestamp().as_millisecond();
                        let row = json!({
                            "at": at, "jobId": job.id(), "name": job.text("name"),
                            "lane": job.target("name"), "repo": repo,
                        });
                        upcoming.push((at, row));
                    }
                }
                let mut shown = public(job);
                shown["nextFireAt"] = next.map_or(Value::Null, Value::from);
                shown
            })
            .collect();
        upcoming.sort_by_key(|(at, _)| *at);
        let upcoming: Vec<Value> = upcoming.into_iter().take(200).map(|(_, row)| row).collect();
        let seen = self.ui_seen.load(Ordering::Relaxed);
        ok(&json!({
            "jobs": listed,
            "running": self.scheduler.running(),
            "upcoming": upcoming,
            "uiAttached": seen > 0 && now - seen <= UI_ATTACH_TTL_MS,
            "externalWake": self.host().external_wake_view(),
        }))
    }

    pub(super) fn changing(&self) -> MutexGuard<'_, ()> {
        self.changing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn create(&self, body: &Value) -> Result<Outcome, Outcome> {
        let _one = self.changing();
        if self.policy().lock {
            return Ok(refused(LOCKED));
        }
        let now = now_ms();
        let mut spec = match normalize_spec(body, now) {
            Ok(spec) => spec,
            Err(why) => return Ok(refused(&why)),
        };
        let armed = spec.get("armed") == Some(&Value::Bool(true));
        spec.insert("armed".to_owned(), false.into());
        let id = job_id(now).ok_or_else(|| Outcome::failed(&"no random bytes"))?;
        let mut job = create_job(spec, now, id);
        if armed {
            if let Some(why) = self.arm_refusal(job.id()) {
                return Ok(refused(&why));
            }
            job = self.arm(&job)?;
            let task = self.host().sync_task(&job, "register");
            job.set("osTask", task);
        }
        let saved = self.scheduler.edit(|jobs| {
            jobs.insert(0, job.clone());
            (true, ())
        });
        if let Err(e) = saved {
            // No job is there to own the task that was registered for it.
            if armed {
                self.host().sync_task(&job, "remove");
            }
            return Err(Outcome::failed(&e));
        }
        let reason = format!(
            "created {} [{}] {}{}",
            job.text("name"),
            job.id(),
            job.text("cron"),
            if job.armed() { " armed" } else { " disarmed" }
        );
        self.host().record(true, false, &reason);
        Ok(ok(&public(&job)))
    }

    /// `updateJob`: the job as it is after `change`, written.
    /// The jobs of `{moves: [{id, from, to}]}` move from folder `from` to `to`, and lose the lane
    /// they named. As the folder change of `desktop/dev.ts` does to its own list: a job whose
    /// signature still fitted is signed again under the new folder, any other keeps its old one and
    /// is suspended when it is next due. No moves: only whether the list can be written now.
    ///
    /// # Errors
    /// Nothing was written.
    pub fn retarget(&self, body: &[u8]) -> Result<(), String> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Move {
            id: String,
            from: String,
            to: String,
        }
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Asked {
            moves: Vec<Move>,
        }
        let asked: Asked = serde_json::from_slice(body).map_err(|_| "not a move".to_owned())?;
        let _one = self.changing();
        let host = self.host();
        self.scheduler.edit(|jobs| {
            let mut moved = false;
            for job in jobs.iter_mut() {
                let Some(ask) = asked.moves.iter().find(|m| m.id == job.id()) else {
                    continue;
                };
                // Asked again after it was done, it moves nothing.
                if job.target("cwd") != Some(ask.from.as_str()) {
                    continue;
                }
                let sign = job.armed() && job.suspended().is_none();
                let key = match sign.then(|| host.arm_key()).transpose() {
                    Ok(key) => key,
                    Err(e) => return (false, Err(e)),
                };
                let fitted = key.filter(|key| key.state(job) == Signed::Ok);
                let Some(Value::Object(target)) = job.0.get_mut("target") else {
                    continue;
                };
                target.insert("cwd".to_owned(), ask.to.clone().into());
                target.remove("laneId");
                if let Some(key) = fitted {
                    let Some(mut armed) = key.arm(job) else {
                        return (false, Err("no random bytes".to_owned()));
                    };
                    let task = host.sync_task(&armed, "register");
                    armed.set("osTask", task);
                    *job = armed;
                }
                moved = true;
            }
            (moved, Ok(()))
        })?
    }

    fn change(&self, id: &str, change: impl FnOnce(&mut Job)) -> Result<Option<Job>, Outcome> {
        self.scheduler
            .edit(|jobs| {
                let Some(job) = jobs.iter_mut().find(|j| j.id() == id) else {
                    return (false, None);
                };
                change(job);
                (true, Some(job.clone()))
            })
            .map_err(|e| Outcome::failed(&e))
    }

    #[expect(clippy::too_many_lines, reason = "the route's steps in their order")]
    fn update(&self, body: &Value) -> Result<Outcome, Outcome> {
        let id = js_string(body.get("id"));
        let empty = Map::new();
        let patch = body
            .get("patch")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let disarm_only = patch.len() == 1 && patch.get("armed") == Some(&Value::Bool(false));
        if self.policy().lock && !disarm_only {
            return Ok(refused(LOCKED));
        }
        let _one = self.changing();
        let Some(current) = self.find(&id) else {
            return Ok(refused(NO_JOB));
        };
        // An edit or a disarm would take another install's task away.
        if let Some(why) = self.host().task_refusal(&current) {
            return Ok(refused(&why));
        }
        let mut asked = Map::new();
        for key in [
            "name",
            "prompt",
            "target",
            "cron",
            "armed",
            "autoApprove",
            "maxMinutes",
            "missed",
            "once",
            "model",
            "report",
        ] {
            let flag = matches!(key, "once" | "report");
            let value = if flag {
                Some(Value::Bool(current.flag(key)))
            } else {
                current.0.get(key).cloned()
            };
            if let Some(value) = value {
                asked.insert(key.to_owned(), value);
            }
        }
        asked.extend(patch.clone());
        let now = now_ms();
        let merged = match normalize_spec(&Value::Object(asked), now) {
            Ok(spec) => spec,
            Err(why) => return Ok(refused(&why)),
        };
        let armed = merged.get("armed") == Some(&Value::Bool(true));
        // Arming a suspended job says "I fixed it": the fires missed meanwhile are not owed.
        let rearmed = armed && (!current.armed() || current.suspended().is_some());
        if rearmed && let Some(why) = self.arm_refusal(&id) {
            return Ok(refused(&why));
        }
        // An edit signs again only what the user signed. A disarm never reads the key.
        let mut key = None;
        let mut signed = false;
        if armed && (rearmed || current.suspended().is_none()) {
            match self.host().arm_key() {
                Ok(found) => {
                    signed = current.armed()
                        && current.suspended().is_none()
                        && found.edit_resigns(&current, armed);
                    key = Some(found);
                }
                Err(e) if current.armed() && !rearmed => {
                    return Ok(refused(&format!(
                        "the scheduled jobs arm key cannot be read right now ({e}); disarm the job, or edit it once the vault can be read"
                    )));
                }
                Err(e) => return Err(Outcome::failed(&e)),
            }
        }
        let recron = merged.get("cron").and_then(Value::as_str) != Some(current.text("cron"));
        // The edit and its signature are one write: nothing ever reads an armed job that does not fit its signature.
        let mut task = None;
        let mut job = self
            .scheduler
            .edit(|jobs| {
                let Some(job) = jobs.iter_mut().find(|j| j.id() == id) else {
                    return (false, Ok(None));
                };
                job.0.extend(merged.clone());
                if rearmed {
                    job.remove("suspended");
                }
                if rearmed || recron {
                    job.set("lastFireAt", now);
                }
                if job.armed() {
                    let key = key.as_ref();
                    let stale = signed
                        && key.and_then(|k| k.snapshot(job)).as_deref()
                            != Some(job.text("armedSnapshot"));
                    if let Some(key) = key.filter(|_| rearmed || stale) {
                        let Some(armed) = key.arm(job) else {
                            return (false, Err("no random bytes"));
                        };
                        *job = armed;
                        task = Some("register");
                    }
                } else if current.armed() {
                    // Disarm clears what was signed too.
                    if !current.text("wakeNonce").is_empty() || current.0.contains_key("osTask") {
                        task = Some("disable");
                    }
                    for key in ["wakeNonce", "armedSnapshot", "armKeyId"] {
                        job.remove(key);
                    }
                }
                (true, Ok(Some(job.clone())))
            })
            .and_then(|done| done.map_err(str::to_owned))
            .map_err(|e| Outcome::failed(&e))?;
        // The OS command takes as long as it takes. A run that ends meanwhile writes its row, so afterwards only
        // what this request learned is written.
        if let (Some(action), Some(changed)) = (task, job.as_ref()) {
            let on = if action == "register" {
                changed
            } else {
                &current
            };
            let told = self.host().sync_task(on, action);
            job = self.change(&id, |job| job.set("osTask", told))?;
            // A run that switched the job off meanwhile found no task to switch off.
            if action == "register"
                && let Some(job) = job.as_ref().filter(|j| !j.armed())
            {
                self.host().sync_task(job, "disable");
            }
        }
        let turned = match (patch.contains_key("armed"), armed) {
            (false, _) => "",
            (true, true) => " armed",
            (true, false) => " disarmed",
        };
        let name = merged.get("name").and_then(Value::as_str).unwrap_or("");
        self.host()
            .record(true, false, &format!("updated {name} [{id}]{turned}"));
        Ok(answer(&job.map_or_else(
            || json!({ "ok": true, "data": null }),
            |job| json!({ "ok": true, "data": public(&job) }),
        )))
    }

    fn delete(&self, body: &Value) -> Result<Outcome, Outcome> {
        let id = js_string(body.get("id"));
        if self.policy().lock {
            return Ok(refused(LOCKED));
        }
        let _one = self.changing();
        let before = self.jobs();
        let elsewhere = before
            .iter()
            .filter(|j| j.id() == id)
            .find_map(|j| self.host().task_refusal(j));
        if let Some(why) = elsewhere {
            return Ok(refused(&why));
        }
        let gone = self
            .scheduler
            .edit(|jobs| {
                let at = jobs.iter().position(|j| j.id() == id);
                let gone = at.map(|_| {
                    let mut gone = None;
                    jobs.retain(|j| {
                        let is = j.id() == id;
                        if is && gone.is_none() {
                            gone = Some(j.clone());
                        }
                        !is
                    });
                    gone
                });
                (at.is_some(), gone.flatten())
            })
            .map_err(|e| Outcome::failed(&e))?;
        let Some(gone) = gone else {
            return Ok(refused(NO_JOB));
        };
        if !gone.text("wakeNonce").is_empty() || gone.0.contains_key("osTask") {
            self.host().sync_task(&gone, "remove");
        }
        self.host().record(true, false, &format!("deleted [{id}]"));
        Ok(ok(&json!({ "deleted": true })))
    }

    fn run_now(&self, body: &Value) -> Outcome {
        let policy = self.policy();
        if policy.lock {
            return refused(LOCKED);
        }
        let Some(job) = self.find(&js_string(body.get("id"))) else {
            return refused(NO_JOB);
        };
        if !policy.enabled {
            return refused(DISABLED);
        }
        if self.scheduler.running().iter().any(|id| id == job.id()) {
            return refused("this job is running right now");
        }
        // A manual run does not move the schedule's cursor past a future fire.
        let now = now_ms();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::as_conversions,
            reason = "ms"
        )]
        let cursor = job
            .num("lastFireAt")
            .or_else(|| job.num("createdAt"))
            .map_or(now, |at| at as i64);
        let scheduler = self.scheduler.clone();
        let started = thread::Builder::new()
            .name("job run".into())
            .spawn(move || scheduler.fire(&job, cursor, now, true));
        match started {
            Ok(_) => ok(&json!({ "started": true })),
            Err(e) => Outcome::failed(&e),
        }
    }

    fn external_wake(&self, body: &Value) -> Result<Outcome, Outcome> {
        let on = body.get("enabled") == Some(&Value::Bool(true));
        if on && self.policy().external_wake_forced_off {
            return Ok(refused(
                "your organization keeps scheduled jobs in-app (jobs.allowExternalWake is off)",
            ));
        }
        let _one = self.changing();
        self.host()
            .launcher
            .change(|values| {
                values.insert("jobsExternalWake".to_owned(), on.into());
            })
            .map_err(|e| Outcome::failed(&e))?;
        self.apply_external_wake(on)?;
        Ok(ok(&self.host().external_wake_view()))
    }

    fn wake(&self, id: &str, body: &Value) -> Outcome {
        let trigger: String = body
            .get("trigger")
            .filter(|v| !v.is_null())
            .map_or_else(|| "os".to_owned(), |v| js_string(Some(v)))
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            .take(32)
            .collect();
        let trigger = if trigger.is_empty() { "os" } else { &trigger };
        let now = now_ms();
        let job = self.find(id);
        let key = self.host().arm_key().ok();
        let verdict = wake_verdict(
            job.as_ref(),
            key.as_ref(),
            &Wake {
                nonce: body.get("nonce").and_then(Value::as_str).unwrap_or(""),
                now,
                running: self.scheduler.running().iter().any(|r| r == id),
                allow_external_wake: self.host().external_wake().allow_external_wake,
            },
        );
        let word = verdict.map_or_else(Refusal::word, |_| "woken");
        self.host().record(
            verdict.is_ok(),
            verdict.is_err(),
            &format!("wake [{id}] via {trigger}: {word}"),
        );
        match (verdict, job) {
            (Ok(fire_at), Some(job)) => {
                self.scheduler.wake(job, fire_at, now);
                ok(&json!({ "fireAt": number_of(fire_at) }))
            }
            _ => answer(&json!({
                "ok": false, "refused": word, "error": format!("wake refused: {word}"),
            })),
        }
    }

    /// The agents a job can name: the live ones first, then each the ledger remembers.
    fn targets(&self) -> Outcome {
        let mut seen = Vec::new();
        let mut targets: Vec<Value> = self
            .host()
            .fleet
            .lanes()
            .lane_views()
            .into_iter()
            .filter(|l| l.status != lucid_features::lanes::view::LaneStatus::Stopped)
            .map(|l| {
                seen.push(l.id.clone());
                let mut row = json!({
                    "laneId": l.id, "name": l.name, "cwd": l.cwd, "model": l.model, "live": true,
                });
                if let Some(repo) = repo_name(l.repo.as_ref()) {
                    row["repo"] = repo.into();
                }
                row
            })
            .collect();
        let mut remembered = 0;
        for row in ledger(&self.host().home).into_iter().rev() {
            if remembered == 60 {
                break;
            }
            if seen.contains(&row.lane_id) {
                continue;
            }
            seen.push(row.lane_id.clone());
            let mut target = json!({
                "laneId": row.lane_id, "name": row.name, "cwd": row.cwd, "live": false,
            });
            if let Some(model) = row.model {
                target["model"] = model.into();
            }
            targets.push(target);
            remembered += 1;
        }
        ok(&json!({ "targets": targets }))
    }
}

fn number_of(ms: i64) -> Value {
    #[expect(clippy::cast_precision_loss, clippy::as_conversions, reason = "ms")]
    number(ms as f64)
}

/// The job id of a `/api/jobs/<id>/wake` path.
fn woken_id(path: &str) -> Option<&str> {
    let id = path.strip_prefix("/api/jobs/")?.strip_suffix("/wake")?;
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    ((1..=64).contains(&id.len()) && id.chars().all(plain)).then_some(id)
}

impl Local for JobsGroup {
    fn group(&self) -> &'static str {
        GROUP
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        let json = || body_json(body);
        let done = match (asked.method, asked.path) {
            ("GET", "/api/jobs") => Ok(self.list()),
            ("GET", "/api/jobs/targets") => Ok(self.targets()),
            ("POST", "/api/jobs") => json().and_then(|b| self.create(&b)),
            ("POST", "/api/jobs/update") => json().and_then(|b| self.update(&b)),
            ("POST", "/api/jobs/delete") => json().and_then(|b| self.delete(&b)),
            ("POST", "/api/jobs/run") => json().map(|b| self.run_now(&b)),
            ("POST", "/api/jobs/external-wake") => json().and_then(|b| self.external_wake(&b)),
            ("POST", path) => match woken_id(path) {
                Some(id) => json().map(|b| self.wake(id, &b)),
                None => Ok(Outcome::error(hyper::StatusCode::NOT_FOUND, "not found")),
            },
            _ => Ok(Outcome::error(hyper::StatusCode::NOT_FOUND, "not found")),
        };
        done.unwrap_or_else(|failed| failed)
    }
}
