// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A switch-off or delete of an OS task that the system refused is tried again at the next start.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use lucid_jobs::scheduled::os_schedule::{ApplyResult, Platform, TaskPlan, WakeTaskAction};
use lucid_jobs::scheduled::os_task::{ExternalWakeState, JobOsTasks, Launcher, OsTaskDeps};
use lucid_jobs::scheduled::store::Job;
use serde_json::{Value, json};

struct Fake {
    file: PathBuf,
    works: Cell<bool>,
    asked: RefCell<Vec<WakeTaskAction>>,
}

impl OsTaskDeps for Fake {
    fn platform(&self) -> Platform {
        Platform::Linux
    }
    fn policy(&self) -> ExternalWakeState {
        ExternalWakeState {
            enabled: true,
            allow_external_wake: true,
            off_reason: None,
        }
    }
    fn launcher(&self) -> Result<Launcher, String> {
        Err("none".to_owned())
    }
    fn apply(&self, _: &TaskPlan, action: WakeTaskAction) -> ApplyResult {
        self.asked.borrow_mut().push(action);
        ApplyResult {
            ok: self.works.get(),
            output: String::new(),
        }
    }
    fn now(&self) -> i64 {
        0
    }
    fn removals_file(&self) -> Option<PathBuf> {
        Some(self.file.clone())
    }
}

#[expect(clippy::fn_params_excessive_bools, reason = "with or without a task")]
fn job(id: &str, task: bool) -> Job {
    let mut value = json!({ "id": id, "armed": false });
    if task {
        value["osTask"] = json!({ "platform": "linux", "registered": true });
    }
    let Value::Object(map) = value else {
        unreachable!("an object")
    };
    Job(map)
}

#[test]
fn a_refused_switch_off_or_removal_is_tried_again_until_it_goes_through() {
    use WakeTaskAction::{Disable, Remove};
    let file = std::env::temp_dir().join(format!("lucid-removals-{}", std::process::id()));
    let fake = Fake {
        file: file.clone(),
        works: Cell::new(false),
        asked: RefCell::default(),
    };
    let tasks = JobOsTasks { deps: &fake };
    let off = job("job_off", true);
    let _ = tasks.sync(&job("job_gone", true), Remove);
    let _ = tasks.sync(&off, Disable);
    // Nothing to try again for a job that never had a task.
    let _ = tasks.sync(&job("job_none", false), Remove);
    let kept = [off];
    tasks.retry_removals(&kept);
    fake.works.set(true);
    tasks.retry_removals(&kept);
    tasks.retry_removals(&kept);
    assert_eq!(
        *fake.asked.borrow(),
        [Remove, Disable, Remove, Remove, Disable, Remove, Disable]
    );
    assert!(!file.exists());
}
