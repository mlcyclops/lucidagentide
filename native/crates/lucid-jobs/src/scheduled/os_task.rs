// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the engine does to a job's OS task when the job is armed, disarmed or deleted, and at its
//! start (port of `desktop/job_os_task.ts`).
//!
//! Disable and remove are built from the job id alone, so a job whose schedule or launcher can no
//! longer be planned still loses its task. A register the planner refuses removes the task the job
//! had, so it never keeps firing on the old times.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::scheduled::os_schedule::{
    ApplyResult, PlanRequest, Platform, TaskPlan, WakeTaskAction, truthy, wake_task_plan,
    wake_task_removal_plan,
};
use crate::scheduled::store::Job;

/// The text every unregistered state ends with, so the Jobs sheet can show it as is.
pub const STAY_OPEN: &str = "LUCID must stay open for this job";
/// What an armed job with no arm-time nonce or snapshot shows.
pub const REARM_TO_KEEP: &str = "armed without LUCID's arm record (set before this version, or changed outside LUCID): re-arm to keep this job running";
/// What an install that is one of several on the job list says to a change of a job another install runs.
pub const RUN_ELSEWHERE: &str = "This job is run by the installed LUCID. Change it there.";

const WAKE_OFF: &str = "running while LUCID is closed is off";

/// Whether external wake is on, and why not (the sheet shows `off_reason` as is).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "a plain result record")]
pub struct ExternalWakeState {
    /// Scheduled jobs are on.
    pub enabled: bool,
    /// Jobs may run while LUCID is closed.
    pub allow_external_wake: bool,
    /// Why not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub off_reason: Option<String>,
}

/// What decides [`external_wake_state`].
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the caller fills every field")]
#[expect(clippy::struct_excessive_bools, reason = "the five switches")]
pub struct WakeSwitches {
    /// Scheduled jobs are on.
    pub enabled: bool,
    /// Managed policy turned external wake on.
    pub managed_on: bool,
    /// Managed policy forced it off.
    pub managed_off: bool,
    /// The user turned it on.
    pub user_on: bool,
    /// The arm key is sealed by the OS vault.
    pub key_sealed: bool,
}

/// External wake is off by default. It is on only when scheduled jobs are on, managed policy did not
/// force it off, the organization or the user turned it on, and the arm key is sealed by the OS vault.
#[must_use]
pub fn external_wake_state(o: WakeSwitches) -> ExternalWakeState {
    let off = |reason: &str| ExternalWakeState {
        enabled: o.enabled,
        allow_external_wake: false,
        off_reason: Some(reason.to_owned()),
    };
    if !o.enabled {
        return off("your organization has turned scheduled jobs off (jobs.enabled is false)");
    }
    if o.managed_off {
        return off(
            "your organization keeps scheduled jobs in-app (jobs.allowExternalWake is off)",
        );
    }
    if !o.managed_on && !o.user_on {
        return off("running while LUCID is closed is off (turn it on at the top of this sheet)");
    }
    if !o.key_sealed {
        return off(
            "no OS key store is available to protect the jobs (running while LUCID is closed needs one)",
        );
    }
    ExternalWakeState {
        enabled: true,
        allow_external_wake: true,
        off_reason: None,
    }
}

/// The wake state engine start reconciles OS tasks against, or `None` to leave every registered task
/// as it is: a key that cannot be read right now (a locked vault) is not "no OS key store".
pub fn startup_wake<E>(
    read_key: impl FnOnce() -> Result<(), E>,
    wake: impl FnOnce() -> ExternalWakeState,
    on_key_error: impl FnOnce(E),
) -> Option<ExternalWakeState> {
    match read_key() {
        Ok(()) => Some(wake()),
        Err(e) => {
            on_key_error(e);
            None
        }
    }
}

/// A job's `osTask`, as the object the file holds.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(transparent)]
#[expect(clippy::exhaustive_structs, reason = "the stored object")]
pub struct OsTaskState(pub Map<String, Value>);

impl OsTaskState {
    fn unregistered(platform: Platform) -> Self {
        let mut o = Map::new();
        o.insert("platform".to_owned(), platform.as_str().into());
        o.insert("registered".to_owned(), false.into());
        Self(o)
    }

    fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.0.insert(key.to_owned(), value.into());
        self
    }

    /// Whether the OS has the task.
    #[must_use]
    pub fn registered(&self) -> bool {
        truthy(self.0.get("registered"))
    }

    /// Why it does not.
    #[must_use]
    pub fn reason(&self) -> Option<&str> {
        self.0
            .get("reason")
            .and_then(Value::as_str)
            .filter(|r| !r.is_empty())
    }
}

/// The command an OS task runs.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the caller fills every field")]
pub struct Launcher {
    /// The program.
    pub exe: String,
    /// Arguments before `job wake`.
    pub exe_args: Vec<String>,
}

/// What syncing a task takes from the engine.
pub trait OsTaskDeps {
    /// The system the tasks are on ([`Platform::current`] in the engine).
    fn platform(&self) -> Platform;
    /// Whether external wake is on.
    fn policy(&self) -> ExternalWakeState;
    /// The launcher a task may point at.
    ///
    /// # Errors
    /// Why this install has none.
    fn launcher(&self) -> Result<Launcher, String>;
    /// [`apply_wake_task`](crate::scheduled::os_schedule::apply_wake_task) in the engine.
    fn apply(&self, plan: &TaskPlan, action: WakeTaskAction) -> ApplyResult;
    /// The time in milliseconds.
    fn now(&self) -> i64;
    /// `LUCID_JOB_TASK_OWNER`: the name of this install when it is one of several on one job list.
    fn owner(&self) -> Option<&str> {
        None
    }
    /// `%SystemRoot%`.
    fn system_root(&self) -> Option<String> {
        std::env::var("SystemRoot").ok()
    }
    /// Told about every failure.
    fn on_failure(&self, _job: &Job, _action: WakeTaskAction, _reason: &str) {}
    /// Where the ids of tasks the OS refused to switch off or remove wait for the next start.
    fn removals_file(&self) -> Option<PathBuf> {
        None
    }
}

/// The ids that wait; none when there is no file or it does not parse.
fn waiting(file: &Path) -> Vec<String> {
    fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

#[expect(clippy::fn_params_excessive_bools, reason = "one fact about one id")]
fn keep_waiting(deps: &dyn OsTaskDeps, job: &Job, action: WakeTaskAction, id: &str, wait: bool) {
    let Some(file) = deps.removals_file() else {
        return;
    };
    let mut ids = waiting(&file);
    if ids.iter().any(|kept| kept == id) == wait {
        return;
    }
    if wait {
        ids.push(id.to_owned());
    } else {
        ids.retain(|kept| kept != id);
    }
    let written = if ids.is_empty() {
        fs::remove_file(&file)
    } else {
        let folder = file.parent().map_or(Ok(()), fs::create_dir_all);
        folder.and_then(|()| fs::write(&file, serde_json::to_string(&ids)?))
    };
    if let Err(e) = written {
        let why = format!("the task is not noted for another try: {e}");
        deps.on_failure(job, action, &why);
    }
}

/// Registers, disables or removes a job's OS task. The result is stored on the job (`osTask`).
pub fn sync_job_os_task(job: &Job, action: WakeTaskAction, deps: &dyn OsTaskDeps) -> OsTaskState {
    let platform = deps.platform();
    let unregistered = |reason: String| OsTaskState::unregistered(platform).with("reason", reason);
    let fail = |reason: String| {
        deps.on_failure(job, action, &reason);
        // The planner's refusals already say LUCID must stay open; say it once.
        let say = action == WakeTaskAction::Register
            && !reason.to_ascii_lowercase().contains("must stay open");
        unregistered(if say {
            format!("{reason}; {STAY_OPEN}")
        } else {
            reason
        })
    };
    let removal = || wake_task_removal_plan(platform, job.id(), None).map(TaskPlan::Control);
    if action != WakeTaskAction::Register {
        let plan = match removal() {
            Ok(plan) => plan,
            Err(e) => return fail(e.message),
        };
        let r = deps.apply(&plan, action);
        return if r.ok {
            OsTaskState::unregistered(platform)
        } else if r.output.is_empty() {
            fail(format!("the OS refused to {} the task", action.as_str()))
        } else {
            fail(r.output)
        };
    }
    let policy = deps.policy();
    if !policy.enabled {
        return unregistered(format!(
            "your organization has turned scheduled jobs off (jobs.enabled is false); {STAY_OPEN}"
        ));
    }
    if !policy.allow_external_wake {
        let why = policy.off_reason.as_deref().unwrap_or(WAKE_OFF);
        return unregistered(format!("{why}; {STAY_OPEN}"));
    }
    let planned = deps.launcher().and_then(|l| {
        let system_root = deps.system_root();
        let plan = wake_task_plan(&PlanRequest {
            platform,
            job,
            exe: &l.exe,
            exe_args: &l.exe_args,
            now: deps.now(),
            system_root: system_root.as_deref(),
        })
        .map_err(|e| e.message)?;
        Ok((plan, launcher_key(&l.exe, &l.exe_args)))
    });
    let (plan, launcher) = match planned {
        Ok(planned) => planned,
        Err(reason) => {
            // The task registered for the job's previous schedule must not keep firing. An unsafe
            // id has no task.
            if let Ok(plan) = removal() {
                deps.apply(&plan, WakeTaskAction::Remove);
            }
            return fail(reason);
        }
    };
    let r = deps.apply(&TaskPlan::Full(plan), WakeTaskAction::Register);
    if r.ok {
        let state = OsTaskState::unregistered(platform)
            .with("registered", true)
            .with("launcher", launcher);
        match deps.owner().filter(|o| !o.is_empty()) {
            Some(owner) => state.with("owner", owner),
            None => state,
        }
    } else if r.output.is_empty() {
        fail("the OS refused the task".to_owned())
    } else {
        fail(r.output)
    }
}

/// What [`ephemeral_install_reason`] looks at.
#[derive(Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the caller fills every field")]
pub struct InstallFacts<'a> {
    /// The system.
    pub platform: Platform,
    /// Where LUCID runs from.
    pub repo_dir: &'a str,
    /// The environment.
    pub env: &'a dyn Fn(&str) -> Option<String>,
    /// The temporary folder.
    pub tmp_dir: &'a str,
    /// A packaged app.
    pub packaged: bool,
    /// An NSIS uninstaller is beside it.
    pub has_uninstaller: bool,
    /// An install that is removed by deleting its folder.
    pub leaves_tasks: bool,
}

impl std::fmt::Debug for InstallFacts<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InstallFacts")
            .field("platform", &self.platform)
            .field("repo_dir", &self.repo_dir)
            .field("tmp_dir", &self.tmp_dir)
            .field("packaged", &self.packaged)
            .field("has_uninstaller", &self.has_uninstaller)
            .field("leaves_tasks", &self.leaves_tasks)
            .finish_non_exhaustive()
    }
}

/// Why this install cannot carry an OS task, or `None`. An OS task outlives LUCID, so it may only
/// point at a launcher that is still there after LUCID closes, and only on an install whose removal
/// takes the task with it.
#[must_use]
pub fn ephemeral_install_reason(o: &InstallFacts<'_>) -> Option<&'static str> {
    let fold = matches!(o.platform, Platform::Win32 | Platform::Darwin);
    let norm = |p: &str| {
        let s = p.replace('\\', "/");
        let s = s.trim_end_matches('/');
        if fold { s.to_lowercase() } else { s.to_owned() }
    };
    let env = |key: &str| (o.env)(key).filter(|v| !v.is_empty());
    let repo = norm(o.repo_dir);
    let under = |root: Option<&str>| {
        root.filter(|r| !r.is_empty()).is_some_and(|root| {
            let root = norm(root);
            repo.strip_prefix(&root)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    };
    if env("APPIMAGE").is_some() || under(env("APPDIR").as_deref()) {
        return Some(
            "LUCID is running as an AppImage, whose files are gone once LUCID closes (install the .deb or .rpm package to run jobs while LUCID is closed)",
        );
    }
    if env("PORTABLE_EXECUTABLE_DIR").is_some() || env("PORTABLE_EXECUTABLE_FILE").is_some() {
        return Some(
            "LUCID is running as the portable build, which unpacks into a temporary folder (install LUCID with the Setup installer to run jobs while LUCID is closed)",
        );
    }
    if o.platform == Platform::Darwin
        && (repo.contains("/apptranslocation/") || repo.starts_with("/volumes/"))
    {
        return Some(
            "LUCID is running from a disk image or a translocated copy (move LUCID to Applications and open it from there to run jobs while LUCID is closed)",
        );
    }
    if under(Some(o.tmp_dir)) {
        return Some("LUCID is running from a temporary folder");
    }
    if o.leaves_tasks {
        return Some(
            "this LUCID is removed by deleting its folder, which would leave the OS task behind (arm the job in the installed LUCID to run it while LUCID is closed)",
        );
    }
    if o.platform == Platform::Win32 && o.packaged && !o.has_uninstaller {
        return Some(
            "this kind of LUCID install (MSI, Microsoft Store or portable) cannot remove the OS task when LUCID is uninstalled (install LUCID with the Setup installer to run jobs while LUCID is closed)",
        );
    }
    None
}

/// The OS task command line, for telling a moved launcher from the one a task was registered with.
#[must_use]
pub fn launcher_key(exe: &str, exe_args: &[String]) -> String {
    std::iter::once(exe)
        .chain(exe_args.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether the reconcile checks that registered tasks point at this install's launcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "undefined, null and a string")]
pub enum LauncherCheck<'a> {
    /// It does not.
    Unchecked,
    /// This install has none: every such task is registered again (and so removed).
    Missing,
    /// The [`launcher_key`] of this install.
    Key(&'a str),
}

/// What one reconcile goes by.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the caller fills every field")]
pub struct Reconcile<'a> {
    /// The wake state; `None` leaves registered tasks as they are.
    pub wake: Option<&'a ExternalWakeState>,
    /// The user just turned external wake on: every armed job without a task gets one.
    pub register: bool,
    /// See [`LauncherCheck`].
    pub launcher: LauncherCheck<'a>,
    /// The name of this install when it is one of several on the list.
    pub owner: Option<&'a str>,
}

fn os_task<'a>(job: &'a Job, key: &str) -> Option<&'a Value> {
    job.0.get("osTask")?.get(key)
}

/// Whether the job's task was registered with a launcher other than this install's.
fn moved(job: &Job, launcher: LauncherCheck<'_>) -> bool {
    match launcher {
        LauncherCheck::Unchecked => false,
        LauncherCheck::Missing => os_task(job, "launcher") != Some(&Value::Null),
        LauncherCheck::Key(key) => os_task(job, "launcher").and_then(Value::as_str) != Some(key),
    }
}

/// What the engine does to the list at start, before the tick runs; the ids it changed. Nothing here
/// arms a job.
///
/// - An armed job with no nonce or no snapshot is disarmed, says why, and its task is disabled.
/// - A job that is not armed (or is suspended) and still says its task is registered has it disabled.
/// - With external wake off, every registered task is disabled, and its reason says why.
/// - With it on and a launcher given, a task with another launcher is registered again.
/// - With it on and `register` set, every armed job without a registered task gets one.
/// - With an `owner`, the rules about a task of a job that is still armed hold only for the tasks
///   this install registered.
pub fn reconcile_job_os_tasks(
    jobs: &mut [Job],
    o: &Reconcile<'_>,
    sync: &mut dyn FnMut(&Job, WakeTaskAction) -> OsTaskState,
) -> Vec<String> {
    let mut changed = Vec::new();
    let wake_off = o.wake.filter(|w| !w.allow_external_wake);
    for j in jobs {
        let armed = j.armed();
        let suspended = truthy(j.0.get("suspended"));
        let registered = truthy(os_task(j, "registered"));
        let mine = o
            .owner
            .is_none_or(|owner| os_task(j, "owner").and_then(Value::as_str) == Some(owner));
        let state = if armed && (!truthy(j.0.get("wakeNonce")) || !truthy(j.0.get("armedSnapshot")))
        {
            changed.push(j.id().to_owned());
            j.set("armed", false);
            j.set("suspended", REARM_TO_KEEP);
            j.remove("wakeNonce");
            j.remove("armedSnapshot");
            j.remove("armKeyId");
            let r = sync(j, WakeTaskAction::Disable);
            if r.reason().is_some() {
                r
            } else {
                r.with("reason", REARM_TO_KEEP)
            }
        } else if (!armed || suspended) && registered {
            changed.push(j.id().to_owned());
            sync(j, WakeTaskAction::Disable)
        } else if let Some(wake) = wake_off
            && registered
            && mine
        {
            changed.push(j.id().to_owned());
            let r = sync(j, WakeTaskAction::Disable);
            if r.reason().is_some() {
                r
            } else {
                let why = wake.off_reason.as_deref().unwrap_or(WAKE_OFF);
                r.with("reason", format!("{why}; {STAY_OPEN}"))
            }
        } else if wake_off.is_none()
            && armed
            && !suspended
            // A task at another launcher is registered again; with `register`, so is a missing one.
            && ((registered && mine && moved(j, o.launcher))
                || (o.register && !registered && truthy(j.0.get("wakeNonce"))))
        {
            changed.push(j.id().to_owned());
            sync(j, WakeTaskAction::Register)
        } else {
            continue;
        };
        j.set("osTask", Value::Object(state.0));
    }
    changed
}

/// [`RUN_ELSEWHERE`] when `job` has a registered system task that the install named `owner` did not
/// register; always `None` for an install without a name. An edit, a disarm or a delete made here
/// would take that task away, so the route refuses it before anything is written.
#[must_use]
pub fn change_refusal(job: &Job, owner: Option<&str>) -> Option<&'static str> {
    let owner = owner?;
    (os_task(job, "registered") == Some(&Value::Bool(true))
        && os_task(job, "owner").and_then(Value::as_str) != Some(owner))
    .then_some(RUN_ELSEWHERE)
}

/// What a caller of [`JobOsTasks::reconcile`] says; the owner comes from the deps.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the caller fills every field")]
pub struct ReconcileAsk<'a> {
    /// The wake state to go by.
    pub wake: WakeArg<'a>,
    /// See [`Reconcile::register`].
    pub register: bool,
    /// See [`LauncherCheck`].
    pub launcher: LauncherCheck<'a>,
}

/// The wake state a reconcile of [`JobOsTasks`] uses.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_enums, reason = "asked for or given")]
pub enum WakeArg<'a> {
    /// Ask [`OsTaskDeps::policy`].
    Policy,
    /// What [`startup_wake`] said; `None` leaves registered tasks alone.
    Given(Option<&'a ExternalWakeState>),
}

/// The tasks of one install, bound to its `deps`: the policy and the owner hold at every place the
/// engine calls it.
#[derive(Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "only the deps")]
pub struct JobOsTasks<'a> {
    /// The engine's side.
    pub deps: &'a dyn OsTaskDeps,
}

impl std::fmt::Debug for JobOsTasks<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobOsTasks").finish_non_exhaustive()
    }
}

impl JobOsTasks<'_> {
    /// [`sync_job_os_task`], except that a task another install registered stays as it is when it
    /// is asked to register: the task names only the job, so it stays right.
    #[must_use]
    pub fn sync(&self, job: &Job, action: WakeTaskAction) -> OsTaskState {
        if action == WakeTaskAction::Register
            && change_refusal(job, self.deps.owner()).is_some()
            && let Some(Value::Object(kept)) = job.0.get("osTask")
        {
            return OsTaskState(kept.clone());
        }
        let state = sync_job_os_task(job, action, self.deps);
        // A task that may still be there and was to go is tried again; one that is gone or registered anew waits no
        // more.
        let keep = |wait| keep_waiting(self.deps, job, action, job.id(), wait);
        let gone = if action == WakeTaskAction::Register {
            state.registered()
        } else {
            state.reason().is_none()
        };
        if gone {
            keep(false);
        } else if action != WakeTaskAction::Register && truthy(os_task(job, "registered")) {
            keep(true);
        }
        state
    }

    /// Tries the switch-offs and removals the OS refused once more. `jobs`: the list as it is.
    pub fn retry_removals(&self, jobs: &[Job]) {
        let Some(file) = self.deps.removals_file() else {
            return;
        };
        for id in waiting(&file) {
            let job = jobs.iter().find(|j| j.id() == id);
            let action = if job.is_some() {
                WakeTaskAction::Disable
            } else {
                WakeTaskAction::Remove
            };
            if !job.is_some_and(|j| j.armed() && j.suspended().is_none())
                // An unsafe id has no task.
                && let Ok(plan) = wake_task_removal_plan(self.deps.platform(), &id, None)
                && !self.deps.apply(&TaskPlan::Control(plan), action).ok
            {
                continue;
            }
            let about = job.cloned().unwrap_or_else(|| Job(Map::new()));
            keep_waiting(self.deps, &about, action, &id, false);
        }
    }

    /// [`change_refusal`] for this install.
    #[must_use]
    pub fn refusal(&self, job: &Job) -> Option<&'static str> {
        change_refusal(job, self.deps.owner())
    }

    /// [`reconcile_job_os_tasks`] for this install.
    pub fn reconcile(&self, jobs: &mut [Job], ask: ReconcileAsk<'_>) -> Vec<String> {
        let policy;
        let wake = match ask.wake {
            WakeArg::Policy => {
                policy = self.deps.policy();
                Some(&policy)
            }
            WakeArg::Given(wake) => wake,
        };
        reconcile_job_os_tasks(
            jobs,
            &Reconcile {
                wake,
                register: ask.register,
                launcher: ask.launcher,
                owner: self.deps.owner(),
            },
            &mut |job, action| self.sync(job, action),
        )
    }
}
