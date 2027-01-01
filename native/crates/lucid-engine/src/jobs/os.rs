// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The OS task of a job: what [`lucid_jobs::scheduled::os_task`] needs of this engine (the
//! `osTaskDeps`, `externalWake` and `wakeLauncher` of `desktop/dev.ts`).

use std::path::{Path, PathBuf};

use lucid_jobs::scheduled::os_schedule::{
    ApplyDeps, ApplyResult, Platform, SystemRunner, TaskPlan, WakeTaskAction, apply_wake_task,
    os_tasks_setting,
};
use lucid_jobs::scheduled::os_task::{
    ExternalWakeState, InstallFacts, JobOsTasks, Launcher as TaskLauncher, LauncherCheck,
    OsTaskDeps, REARM_TO_KEEP, ReconcileAsk, WakeArg, WakeSwitches, ephemeral_install_reason,
    external_wake_state, launcher_key, startup_wake,
};
use lucid_jobs::scheduled::scheduler::Host as _;
use lucid_jobs::scheduled::store::Job;
use lucid_policy::managed_config::managed_jobs_policy;
use serde_json::{Value, json};

use super::host::{EngineHost, now_ms};
use super::{JobsGroup, Outcome};
use crate::log::log;

impl EngineHost {
    /// `LUCID_JOB_TASK_OWNER`: an install that runs beside another on the same list.
    fn task_owner(&self) -> Option<&str> {
        self.env
            .get("LUCID_JOB_TASK_OWNER")
            .map(|o| o.trim())
            .filter(|o| !o.is_empty())
    }

    /// `externalWake()`: off unless policy or the user's switch turns it on and the key is sealed.
    pub(super) fn external_wake(&self) -> ExternalWakeState {
        let policy = self.launcher.policy();
        let jobs = managed_jobs_policy(policy.policy.config());
        let key_sealed = self.arm_key().map_or_else(
            |e| {
                log(format_args!(
                    "jobs: the scheduled jobs arm key is unavailable: {e}"
                ));
                false
            },
            |k| k.sealed,
        );
        external_wake_state(WakeSwitches {
            enabled: jobs.enabled,
            managed_on: jobs.allow_external_wake,
            managed_off: jobs.external_wake_forced_off,
            user_on: self.user_switch(),
            key_sealed,
        })
    }

    fn user_switch(&self) -> bool {
        self.launcher
            .values()
            .is_ok_and(|v| v.get("jobsExternalWake") == Some(&Value::Bool(true)))
    }

    /// What the sheet's switch shows.
    pub(super) fn external_wake_view(&self) -> Value {
        let policy = self.launcher.policy();
        let jobs = managed_jobs_policy(policy.policy.config());
        let state = self.external_wake();
        let managed = if jobs.external_wake_forced_off || !jobs.enabled {
            Some("off")
        } else {
            jobs.allow_external_wake.then_some("on")
        };
        let mut view = json!({
            "userOn": self.user_switch(),
            "on": state.allow_external_wake,
            "managed": managed,
            "platform": Platform::current().as_str(),
        });
        if let Some(why) = state.off_reason {
            view["offReason"] = why.into();
        }
        view
    }

    /// `wakeLauncher()`: what an OS task runs.
    fn wake_launcher(&self) -> Result<TaskLauncher, String> {
        let repo = self.launcher.repo_root();
        let packaged = repo.join("../app.asar").exists();
        let has_uninstaller = packaged
            && cfg!(windows)
            && std::fs::read_dir(repo.join("../..")).is_ok_and(|entries| {
                entries.flatten().any(|e| {
                    let name = e.file_name().to_string_lossy().to_lowercase();
                    let exe = Path::new(&name).extension().is_some_and(|x| x == "exe");
                    name.starts_with("uninstall ") && exe
                })
            });
        let text = |p: &Path| p.to_string_lossy().into_owned();
        let env = |name: &str| self.env.get(name).cloned();
        let tmp = std::env::temp_dir();
        let (repo_dir, tmp_dir) = (text(&repo), text(&tmp));
        let ephemeral = ephemeral_install_reason(&InstallFacts {
            platform: Platform::current(),
            repo_dir: &repo_dir,
            env: &env,
            tmp_dir: &tmp_dir,
            packaged,
            has_uninstaller,
            leaves_tasks: self.task_owner().is_some(),
        });
        if let Some(why) = ephemeral {
            return Err(why.to_owned());
        }
        let bin = repo
            .join("bin")
            .join(if cfg!(windows) { "lucid.exe" } else { "lucid" });
        if bin.exists() {
            return Ok(TaskLauncher {
                exe: text(&bin),
                exe_args: Vec::new(),
            });
        }
        // `lucidHostCommand()`: LUCID's bun on the gated launcher.
        let script = repo.join("harness/launcher/lucid_acp.ts");
        let bunfig = repo.join("harness/omp/empty_bunfig.toml");
        self.bun
            .as_deref()
            .filter(|bun| bun.is_absolute() && bun.exists() && script.exists())
            .map(|bun| TaskLauncher {
                exe: text(bun),
                exe_args: vec![
                    format!("--config={}", text(&bunfig)),
                    "--no-env-file".to_owned(),
                    text(&script),
                ],
            })
            .ok_or_else(|| {
                "no lucid launcher was found (bin/lucid, or LUCID's bun with lucid_acp.ts)"
                    .to_owned()
            })
    }

    fn tasks(&self) -> JobOsTasks<'_> {
        JobOsTasks { deps: self }
    }

    /// Registers, disables or removes a job's OS task; the answer is stored on the job.
    pub(super) fn sync_task(&self, job: &Job, action: &str) -> Value {
        let action = match action {
            "register" => WakeTaskAction::Register,
            "disable" => WakeTaskAction::Disable,
            _ => WakeTaskAction::Remove,
        };
        Value::Object(self.tasks().sync(job, action).0)
    }

    /// Why an edit would take another install's task away.
    pub(super) fn task_refusal(&self, job: &Job) -> Option<String> {
        self.tasks().refusal(job).map(str::to_owned)
    }
}

impl OsTaskDeps for EngineHost {
    fn removals_file(&self) -> Option<PathBuf> {
        let mut name = self.jobs_file().into_os_string();
        name.push(".removals");
        Some(name.into())
    }

    fn platform(&self) -> Platform {
        Platform::current()
    }

    fn policy(&self) -> ExternalWakeState {
        self.external_wake()
    }

    fn launcher(&self) -> Result<TaskLauncher, String> {
        self.wake_launcher()
    }

    fn apply(&self, plan: &TaskPlan, action: WakeTaskAction) -> ApplyResult {
        let setting = self
            .env
            .get("LUCID_JOB_OS_TASKS")
            .cloned()
            .or_else(os_tasks_setting);
        apply_wake_task(
            plan,
            action,
            &ApplyDeps {
                home: &self.home,
                runner: &SystemRunner,
                os_tasks: setting.as_deref(),
            },
        )
    }

    fn now(&self) -> i64 {
        now_ms()
    }

    fn owner(&self) -> Option<&str> {
        self.task_owner()
    }

    fn system_root(&self) -> Option<String> {
        self.env.get("SystemRoot").cloned()
    }

    fn on_failure(&self, job: &Job, action: WakeTaskAction, reason: &str) {
        let action = match action {
            WakeTaskAction::Register => "register",
            WakeTaskAction::Disable => "disable",
            WakeTaskAction::Remove => "remove",
        };
        let text = format!("os task {action} failed for [{}]: {reason}", job.id());
        self.record(false, true, &text);
    }
}

impl JobsGroup {
    /// `startJobs`: the list is brought in line with its OS tasks before any job fires.
    pub(super) fn reconcile_at_start(&self) {
        let _one = self.changing();
        let host = self.host();
        host.tasks().retry_removals(&self.jobs());
        if self.jobs().is_empty() {
            return;
        }
        let launcher = host
            .wake_launcher()
            .ok()
            .map(|l| launcher_key(&l.exe, &l.exe_args));
        // A key that cannot be read leaves registered tasks alone: disabling them would stay.
        let wake = startup_wake(
            || host.arm_key().map(drop),
            || host.external_wake(),
            |e| {
                log(format_args!(
                    "jobs: the scheduled jobs arm key is unavailable at start, so OS tasks are left as they are: {e}"
                ));
            },
        );
        let launcher = match (&wake, &launcher) {
            (None, _) => LauncherCheck::Unchecked,
            (Some(_), None) => LauncherCheck::Missing,
            (Some(_), Some(key)) => LauncherCheck::Key(key),
        };
        let changed = self.scheduler.edit(|jobs| {
            let ids = host.tasks().reconcile(
                jobs,
                ReconcileAsk {
                    wake: WakeArg::Given(wake.as_ref()),
                    register: false,
                    launcher,
                },
            );
            let rearm: Vec<String> = jobs
                .iter()
                .filter(|j| ids.iter().any(|id| id == j.id()))
                .filter(|j| j.suspended() == Some(REARM_TO_KEEP))
                .map(|j| j.id().to_owned())
                .collect();
            (!ids.is_empty(), rearm)
        });
        match changed {
            Ok(disarmed) => {
                for id in disarmed {
                    let reason = format!(
                        "disarmed [{id}] at engine start: armed without an arm record; the user must re-arm it"
                    );
                    host.record(false, true, &reason);
                }
            }
            Err(e) => log(format_args!("jobs: the list was not checked at start: {e}")),
        }
    }

    #[expect(clippy::fn_params_excessive_bools, reason = "the switch")]
    /// The user's switch changed: a task for every armed job, or none.
    pub(super) fn apply_external_wake(&self, on: bool) -> Result<(), Outcome> {
        let host = self.host();
        let changed = self
            .scheduler
            .edit(|jobs| {
                let ids = host.tasks().reconcile(
                    jobs,
                    ReconcileAsk {
                        wake: WakeArg::Policy,
                        register: on,
                        launcher: LauncherCheck::Unchecked,
                    },
                );
                (!ids.is_empty(), ids.len())
            })
            .map_err(|e| Outcome::failed(&e))?;
        let turned = if on { "on" } else { "off" };
        let reason = format!(
            "run armed jobs while LUCID is closed turned {turned} ({changed} OS tasks changed)"
        );
        host.record(true, on, &reason);
        Ok(())
    }
}
