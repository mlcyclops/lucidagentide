// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the scheduler of [`lucid_jobs::scheduled`] reaches in this engine (the wiring of
//! `desktop/dev.ts`): the fleet's agents, the ledger, policy, the vault's key and the audit.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use jiff::tz::TimeZone;
use lucid_base::processes::pid_alive;
use lucid_features::lanes::manager::Sink;
use lucid_features::lanes::view::{LaneEvent, LaneStatus};
use lucid_jobs::scheduled::arm::ArmKey;
use lucid_jobs::scheduled::os_schedule::Platform;
use lucid_jobs::scheduled::report::{self, ReportRun};
use lucid_jobs::scheduled::scheduler::{Allowed, Audit, Ended, Host, Lane, Recorded, Turn};
use lucid_jobs::scheduled::store::Job;
use lucid_policy::managed_config::{job_auto_allowed, managed_jobs_policy};
use lucid_vault::engine_vault::{EngineVault, VaultState};
use lucid_vault::vault_store::VaultStore;
use serde_json::Value;
use tokio::sync::watch;

use crate::chat::launch::Launcher;
use crate::fleet::FleetGroup;
use crate::log::log;
use crate::owner_switch::{Guard, Guards};
use crate::owners::OwnerTable;

/// The group's name in the owner table.
pub(super) const GROUP: &str = "jobs";
/// How long a write of the list waits for a change of owner to end.
const HOLD_WAIT: Duration = Duration::from_secs(5);
const KEY_PURPOSE: &str = "scheduled-jobs-arm-snapshot";
const KEY_FILE: &str = "job-arm.key";

/// The scheduler's way into the engine.
pub(super) struct EngineHost {
    pub(super) bun: Option<PathBuf>,
    pub(super) home: PathBuf,
    /// The engine's environment.
    pub(super) env: HashMap<String, String>,
    pub(super) fleet: Arc<FleetGroup>,
    pub(super) launcher: Arc<Launcher>,
    pub(super) vault: Arc<VaultStore>,
    pub(super) served: watch::Receiver<OwnerTable>,
    pub(super) guards: Guards,
    /// An engine the `lucid` command started: no one stops its agents later.
    pub(super) cli_spawned: bool,
    /// Read once; a failure is asked again.
    pub(super) key: Mutex<Option<ArmKey>>,
}

/// Milliseconds since 1970.
pub(super) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// `loadJobArmKey`: derived from the vault's master key where an OS key store keeps it, else the
/// key file of the vault folder, made once.
fn load_arm_key(vault: &EngineVault) -> Result<ArmKey, String> {
    let status = vault.status();
    match status.state {
        VaultState::Ok => match vault.derived_key(KEY_PURPOSE) {
            Ok(Some(key)) => Ok(ArmKey::new(key.expose().to_vec(), true)),
            Ok(None) => Err(
                "the vault master key is unavailable, so the scheduled jobs arm key cannot be derived"
                    .to_owned(),
            ),
            Err(e) => Err(e.to_string()),
        },
        VaultState::Unreadable => Err(format!(
            "the vault cannot be read right now ({}), so the scheduled jobs arm key is unavailable",
            status.detail.as_deref().unwrap_or("unreadable")
        )),
        VaultState::Unavailable => file_key(vault.dir()).map_err(|e| e.to_string()),
    }
}

fn file_key(dir: &Path) -> io::Result<ArmKey> {
    let file = dir.join(KEY_FILE);
    let mut folder = fs::DirBuilder::new();
    folder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
    folder.create(dir)?;
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
    let mut open = OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    match open.open(&file) {
        Ok(mut made) => {
            let text = bytes.iter().fold(String::new(), |mut out, b| {
                let _ = write!(out, "{b:02x}");
                out
            });
            made.write_all(text.as_bytes())?;
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let text = fs::read_to_string(&file)?;
    let key = parse_key(text.trim()).ok_or_else(|| {
        io::Error::other(format!(
            "{} does not hold a scheduled jobs arm key",
            file.display()
        ))
    })?;
    Ok(ArmKey::new(key, false))
}

/// 64 lowercase hex digits.
fn parse_key(text: &str) -> Option<Vec<u8>> {
    let hex = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    if text.len() != 64 || !text.bytes().all(hex) {
        return None;
    }
    text.as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

/// A line of the lane ledger.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct LedgerRow {
    pub(super) lane_id: String,
    pub(super) name: String,
    pub(super) cwd: String,
    pub(super) session_id: String,
    pub(super) model: Option<String>,
    at: f64,
    event: String,
}

/// `readLaneLedger`: torn and foreign lines are passed over.
pub(super) fn ledger(home: &Path) -> Vec<LedgerRow> {
    let text = fs::read_to_string(home.join(".omp/lucid-fleet-lanes.jsonl")).unwrap_or_default();
    text.lines()
        .filter_map(|line| serde_json::from_str::<LedgerRow>(line).ok())
        .filter(|row| {
            !row.session_id.is_empty()
                && row.at.is_finite()
                && matches!(
                    row.event.as_str(),
                    "spawn"
                        | "respawn"
                        | "promote"
                        | "demote"
                        | "probe"
                        | "recover"
                        | "reattach"
                        | "relocate"
                )
        })
        .collect()
}

fn lane_of(view: lucid_features::lanes::view::LaneView) -> Lane {
    Lane {
        status: if view.status == LaneStatus::Stopped {
            "stopped".to_owned()
        } else {
            String::new()
        },
        id: view.id,
        name: view.name,
        cwd: view.cwd,
        model: view.model,
        auto_approve: view.auto_approve,
    }
}

impl EngineHost {
    pub(super) fn jobs_file(&self) -> PathBuf {
        self.env
            .get("LUCID_SCHEDULED_JOBS_FILE")
            .filter(|f| !f.is_empty())
            .map_or_else(
                || self.home.join(".omp/lucid-scheduled-jobs.json"),
                PathBuf::from,
            )
    }

    fn reports_root(&self) -> PathBuf {
        report::reports_root(
            self.env.get("LUCID_DATA_ROOT").map(String::as_str),
            &self.home,
        )
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the event's two two-way fields"
    )]
    /// Writes a security event of category `exec`, type `scheduled_job`.
    pub(super) fn record(&self, allowed: bool, medium: bool, reason: &str) {
        let units: Vec<u16> = reason.encode_utf16().take(200).collect();
        let reason = String::from_utf16_lossy(&units);
        let calls = self.launcher.calls().clone();
        self.launcher.runtime().spawn(async move {
            if let Err(e) = calls.record_job(allowed, medium, &reason).await {
                log(format_args!("jobs: an event is not recorded: {e}"));
            }
        });
    }
}

impl Host for EngineHost {
    type Hold = Guard;

    fn log(&self, line: &str) {
        log(format_args!("{line}"));
    }

    fn hold(&self) -> Option<Guard> {
        self.launcher
            .runtime()
            .block_on(self.guards.take(&self.served, GROUP, HOLD_WAIT))
    }

    fn now(&self) -> i64 {
        now_ms()
    }

    fn allowed(&self) -> Allowed {
        let policy = self.launcher.policy();
        let config = policy.policy.config();
        let jobs = managed_jobs_policy(config);
        Allowed {
            enabled: jobs.enabled,
            wake: self.external_wake().allow_external_wake,
            auto: job_auto_allowed(config),
        }
    }

    fn arm_key(&self) -> Result<ArmKey, String> {
        let mut kept = self.key.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(key) = kept.as_ref() {
            return Ok(key.clone());
        }
        let key = load_arm_key(self.vault.vault())?;
        *kept = Some(key.clone());
        Ok(key)
    }

    fn lanes(&self) -> Vec<Lane> {
        let lanes = self.fleet.lanes();
        lanes.lane_views().into_iter().map(lane_of).collect()
    }

    fn busy(&self, lane_id: &str) -> bool {
        self.fleet.lanes().lane_running(lane_id) == Some(true)
    }

    fn held_elsewhere(&self, lane_id: &str) -> bool {
        let root = self.env.get("LUCID_DATA_ROOT").filter(|r| !r.is_empty());
        let (Some(root), None) = (root, self.fleet.lanes().holders()) else {
            return false;
        };
        let record = Path::new(root).join(format!("lane-holders/{lane_id}.lane.json"));
        let Some(record) = fs::read_to_string(record)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            return false;
        };
        let alive = |key: &str| record[key].as_i64().is_some_and(pid_alive);
        alive("pid") || (!cfg!(windows) && alive("childPid"))
    }

    fn session_elsewhere(&self, session_id: &str) -> bool {
        crate::jobs::listed_elsewhere(&self.home, session_id)
    }

    fn recorded(&self, lane_id: Option<&str>, name: &str, cwd: &str) -> Option<Recorded> {
        let same = |a: &str, b: &str| {
            a.trim_end_matches(['\\', '/']).to_lowercase()
                == b.trim_end_matches(['\\', '/']).to_lowercase()
        };
        ledger(&self.home)
            .into_iter()
            .rev()
            .find(|r| lane_id == Some(r.lane_id.as_str()) || (r.name == name && same(&r.cwd, cwd)))
            .map(|r| Recorded {
                lane_id: r.lane_id,
                name: r.name,
                cwd: r.cwd,
                model: r.model,
                session_id: Some(r.session_id),
            })
    }

    fn recover(&self, recorded: &Recorded) -> Result<Lane, String> {
        self.fleet
            .bring_back(
                &recorded.cwd,
                &recorded.name,
                recorded.model.as_deref(),
                recorded.session_id.as_deref(),
            )
            .map(lane_of)
    }

    fn brought_back_done(&self, lane_id: &str) {
        if self.cli_spawned {
            self.fleet.lanes().stop(lane_id);
        }
    }

    fn set_auto(&self, lane_id: &str, on: bool) {
        if let Err(e) = self.fleet.lanes().set_auto(lane_id, on) {
            log(format_args!(
                "jobs: auto-approve of {lane_id} was not set: {e}"
            ));
        }
    }

    fn set_model(&self, lane_id: &str, model: &str) -> Result<(), String> {
        self.fleet.lanes().set_model(lane_id, model).map(drop)
    }

    fn prompt(&self, lane_id: &str, job: &Job) -> Turn {
        let wants_report = job.flag("report");
        let mut text = job.text("prompt").to_owned();
        if wants_report {
            text.push_str(report::report_instructions());
        }
        let turn = Arc::new(Mutex::new(Turn::default()));
        let heard = Arc::clone(&turn);
        let sink: Sink = Arc::new(move |event: &LaneEvent| {
            let mut turn = heard.lock().unwrap_or_else(PoisonError::into_inner);
            match event {
                LaneEvent::Error(message) => turn.error = Some(message.clone()),
                LaneEvent::Token(text) if wants_report => {
                    turn.answer.push_str(text);
                    // The report keeps the end of the answer.
                    let keep = 2 * report::ANSWER_MAX;
                    if turn.answer.len() > 4 * keep {
                        let from = turn.answer.ceil_char_boundary(turn.answer.len() - 3 * keep);
                        turn.answer.drain(..from);
                    }
                }
                _ => {}
            }
        });
        self.fleet.lanes().prompt(lane_id, &text, &sink, Vec::new());
        let mut turn = turn.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut turn)
    }

    fn cancel(&self, lane_id: &str) {
        self.fleet.lanes().cancel(lane_id);
    }

    fn report(
        &self,
        job: &Job,
        ended: &Ended<'_>,
        answer: &str,
    ) -> Result<(String, String), String> {
        let agent = job.target("name").unwrap_or_default();
        let tz = TimeZone::system();
        #[expect(clippy::cast_precision_loss, clippy::as_conversions, reason = "ms")]
        let run = ReportRun {
            agent,
            job_name: job.text("name"),
            prompt: job.text("prompt"),
            folder: job.target("cwd").unwrap_or_default(),
            model: Some(ended.model),
            started_at: ended.started_at as f64,
            ended_at: ended.ended_at as f64,
            outcome: ended.outcome,
            error: ended.error,
        };
        let page = report::render_report(&run, answer, &tz);
        let file = report::save_report(
            &self.reports_root(),
            agent,
            job.id(),
            run.started_at,
            &page.html,
            &tz,
        )
        .map_err(|e| e.to_string())?;
        let path = file.to_string_lossy().into_owned();
        let platform = Platform::current().as_str();
        let env = |name: &str| self.env.get(name).cloned();
        // A report that does not open is still written.
        if let Err(e) = report::open_report(&path, platform, &env, report::spawn_detached) {
            log(format_args!("jobs: the report was not opened: {e}"));
        }
        Ok((path, page.headline))
    }

    fn own_report(&self, folder: &str, since: i64) -> Option<String> {
        #[expect(clippy::cast_precision_loss, clippy::as_conversions, reason = "ms")]
        report::new_report_in(Path::new(folder), since as f64)
            .map(|file| file.to_string_lossy().into_owned())
    }

    fn disarmed(&self, job: &Job) -> Value {
        self.sync_task(job, "disable")
    }

    fn audit(&self, audit: &Audit<'_>) {
        let reason = format!(
            "{} [{}] {}{}{}",
            audit.name,
            audit.job_id,
            audit.outcome,
            audit
                .lane_id
                .map(|l| format!(" lane {l}"))
                .unwrap_or_default(),
            audit.note.map(|n| format!(": {n}")).unwrap_or_default()
        );
        let allowed = !matches!(
            audit.outcome,
            "error" | "timeout" | "interrupted" | "suspended"
        );
        let medium = !matches!(audit.outcome, "started" | "ok");
        self.record(allowed, medium, &reason);
    }
}
