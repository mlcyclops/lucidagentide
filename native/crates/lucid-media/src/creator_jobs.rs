// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/creator_jobs.ts` (CREATOR-1, ADR-0292): the durable, append-only Creator job ledger.
//! Pure fold plus guarded operations over injected IO ([`JobIo`]).

use lucid_base::json;
use serde::{Deserialize, Serialize};

use crate::jsutil::{join, slice_utf16};
use serde_json::{Value, json};

/// What a Creator job produces (TS `CreatorJobKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum CreatorJobKind {
    /// A capability probe.
    Probe,
    /// A generated image.
    Image,
    /// A sprite sheet.
    Sheet,
    /// An animated GIF.
    Gif,
    /// A meme.
    Meme,
    /// A render.
    Render,
    /// A build.
    Build,
    /// A test run.
    Test,
    /// An alignment pass.
    Align,
}

/// Every job kind, in TS order.
pub const CREATOR_JOB_KINDS: [CreatorJobKind; 9] = [
    CreatorJobKind::Probe,
    CreatorJobKind::Image,
    CreatorJobKind::Sheet,
    CreatorJobKind::Gif,
    CreatorJobKind::Meme,
    CreatorJobKind::Render,
    CreatorJobKind::Build,
    CreatorJobKind::Test,
    CreatorJobKind::Align,
];

/// Where a job is in its life (TS `CreatorJobState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum CreatorJobState {
    /// Admitted, not yet started.
    Queued,
    /// Started, not yet settled.
    Running,
    /// Finished successfully.
    Done,
    /// Finished with an error.
    Failed,
    /// Stopped on request.
    Cancelled,
    /// Refused at admission by the resource governor.
    Refused,
}

/// Every job state, in TS order.
pub const CREATOR_JOB_STATES: [CreatorJobState; 6] = [
    CreatorJobState::Queued,
    CreatorJobState::Running,
    CreatorJobState::Done,
    CreatorJobState::Failed,
    CreatorJobState::Cancelled,
    CreatorJobState::Refused,
];

/// The settled outcomes `finishJob` accepts (TS: `"done" | "failed" | "cancelled"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum JobOutcome {
    /// Finished successfully.
    Done,
    /// Finished with an error.
    Failed,
    /// Stopped on request.
    Cancelled,
}

impl From<JobOutcome> for CreatorJobState {
    fn from(o: JobOutcome) -> Self {
        match o {
            JobOutcome::Done => CreatorJobState::Done,
            JobOutcome::Failed => CreatorJobState::Failed,
            JobOutcome::Cancelled => CreatorJobState::Cancelled,
        }
    }
}

/// What the resource governor measured at the moment this job was admitted (or refused).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobAdmissionSnapshot {
    /// Whether the job was admitted.
    pub ok: bool,
    /// CPU use in percent, when measured.
    pub cpu_pct: Option<f64>,
    /// Memory use in percent, when measured.
    pub mem_pct: Option<f64>,
    /// GPU use in percent, when measured.
    pub gpu_pct: Option<f64>,
    /// VRAM use in percent, when measured.
    pub vram_pct: Option<f64>,
    /// True when GPU numbers could not be read.
    pub gpu_evidence_missing: bool,
    /// Why the governor decided as it did.
    pub reason: String,
}

/// One job as folded from the ledger (TS `CreatorJob`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorJob {
    /// Stable job id.
    pub id: String,
    /// What the job produces.
    pub kind: CreatorJobKind,
    /// Current state.
    pub state: CreatorJobState,
    /// User-facing label, at most 200 UTF-16 units.
    pub label: String,
    /// Provider name, at most 40 UTF-16 units.
    pub provider: String,
    /// Creation time, epoch ms.
    pub created_at: i64,
    /// Start time, epoch ms.
    pub started_at: Option<i64>,
    /// Settle time, epoch ms.
    pub ended_at: Option<i64>,
    /// True once a cancel was requested.
    pub cancel_requested: bool,
    /// Error text; empty when none.
    pub error: String,
    /// TS folds `job.artifacts ?? []`, so a missing array is tolerated.
    #[serde(default)]
    pub artifacts: Vec<String>,
    /// Governor snapshot at admission or start.
    pub admission: Option<JobAdmissionSnapshot>,
}

/// Injected IO. `read_text` returns "" when the file does not exist.
pub trait JobIo {
    /// Create `dir` and its parents.
    fn ensure_dir(&mut self, dir: &str);
    /// Read a whole file; "" when it does not exist.
    fn read_text(&mut self, path: &str) -> String;
    /// Append one line to a file.
    fn append_line(&mut self, path: &str, line: &str);
    /// Current time, epoch ms.
    fn now(&mut self) -> i64;
    /// A fresh unique id.
    fn id(&mut self) -> String;
}

/// The jobs directory under `base`.
pub fn jobs_dir(base: &str) -> String {
    join(&[base, "jobs"])
}

/// The `jobs.jsonl` ledger path under `base`.
pub fn jobs_ledger(base: &str) -> String {
    join(&[&jobs_dir(base), "jobs.jsonl"])
}

/// Bounded history: the newest N jobs are folded.
pub const JOB_HISTORY_MAX: usize = 200;

/// True when the state machine allows `from` to move to `to`.
pub fn can_transition(from: CreatorJobState, to: CreatorJobState) -> bool {
    use CreatorJobState::*;
    matches!(
        (from, to),
        (Queued, Running | Cancelled | Failed | Refused) | (Running, Done | Failed | Cancelled)
    )
}

/// Fold the ledger into live jobs, newest first. Illegal transitions and torn lines are skipped.
pub fn fold_jobs(jsonl: &str) -> Vec<CreatorJob> {
    let mut by_id: Vec<CreatorJob> = Vec::new();
    for line in jsonl.split('\n') {
        let raw = line.trim();
        if raw.is_empty() {
            continue;
        }
        let Ok(rec) = json::parse(raw) else {
            continue;
        };
        let (Some(op), Some(id)) = (
            rec.get("op").and_then(Value::as_str),
            rec.get("id").and_then(Value::as_str),
        ) else {
            continue;
        };
        if op == "create" {
            let Some(job) = rec.get("job") else { continue };
            if !job.get("id").is_some_and(Value::is_string) {
                continue;
            }
            let Ok(job) = serde_json::from_value::<CreatorJob>(job.clone()) else {
                continue;
            };
            match by_id.iter_mut().find(|j| j.id == job.id) {
                Some(slot) => *slot = job,
                None => by_id.push(job),
            }
            continue;
        }
        let Some(cur) = by_id.iter_mut().find(|j| j.id == id) else {
            continue;
        };
        let at = rec.get("at").and_then(Value::as_i64);
        match op {
            "start" => {
                if !can_transition(cur.state, CreatorJobState::Running) {
                    continue;
                }
                let admission = match rec.get("admission") {
                    None | Some(Value::Null) => cur.admission.clone(),
                    Some(v) => match serde_json::from_value(v.clone()) {
                        Ok(a) => Some(a),
                        Err(_) => continue,
                    },
                };
                cur.state = CreatorJobState::Running;
                cur.started_at = at;
                cur.admission = admission;
            }
            "cancel-request" => cur.cancel_requested = true,
            "artifact" => {
                if let Some(a) = rec.get("artifact").and_then(Value::as_str)
                    && !a.is_empty()
                {
                    cur.artifacts.push(a.to_string());
                }
            }
            "finish" => {
                let Some(to) = rec
                    .get("state")
                    .and_then(|v| serde_json::from_value::<CreatorJobState>(v.clone()).ok())
                else {
                    continue;
                };
                if !can_transition(cur.state, to) {
                    continue;
                }
                cur.state = to;
                cur.ended_at = at;
                cur.error = rec
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
            }
            _ => {}
        }
    }
    by_id.sort_by_key(|t| std::cmp::Reverse(t.created_at));
    by_id.truncate(JOB_HISTORY_MAX);
    by_id
}

/// What `create_job` needs (TS `createJob` input).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateJobInput {
    /// What the job produces.
    pub kind: CreatorJobKind,
    /// User-facing label.
    pub label: String,
    /// Provider name; "local" when absent.
    #[serde(default)]
    pub provider: Option<String>,
    /// Governor snapshot; `ok: false` records a refused job.
    #[serde(default)]
    pub admission: Option<JobAdmissionSnapshot>,
}

/// Record a new job. A refused admission (`ok: false`) is written as a `refused` job.
pub fn create_job(io: &mut impl JobIo, base: &str, input: &CreateJobInput) -> CreatorJob {
    let at = io.now();
    let refused = input.admission.as_ref().is_some_and(|a| !a.ok);
    let job = CreatorJob {
        id: io.id(),
        kind: input.kind,
        state: if refused {
            CreatorJobState::Refused
        } else {
            CreatorJobState::Queued
        },
        label: slice_utf16(&input.label, 200),
        provider: slice_utf16(input.provider.as_deref().unwrap_or("local"), 40),
        created_at: at,
        started_at: None,
        ended_at: if refused { Some(at) } else { None },
        cancel_requested: false,
        error: match &input.admission {
            Some(a) if refused => a.reason.clone(),
            _ => String::new(),
        },
        artifacts: Vec::new(),
        admission: input.admission.clone(),
    };
    io.ensure_dir(&jobs_dir(base));
    let line = json!({ "op": "create", "at": at, "id": job.id, "job": job });
    io.append_line(&jobs_ledger(base), &line.to_string());
    job
}

/// Move a queued job to running. False when the job is unknown or the transition is illegal.
pub fn start_job(
    io: &mut impl JobIo,
    base: &str,
    id: &str,
    admission: Option<&JobAdmissionSnapshot>,
) -> bool {
    let Some(cur) = find(io, base, id) else {
        return false;
    };
    if !can_transition(cur.state, CreatorJobState::Running) {
        return false;
    }
    let mut line = json!({ "op": "start", "at": io.now(), "id": id });
    if let Some(a) = admission {
        line["admission"] = json!(a);
    }
    io.append_line(&jobs_ledger(base), &line.to_string());
    true
}

/// Attach an artifact id to a job. False when the job is unknown or the id is empty.
pub fn record_job_artifact(io: &mut impl JobIo, base: &str, id: &str, artifact_id: &str) -> bool {
    if find(io, base, id).is_none() || artifact_id.is_empty() {
        return false;
    }
    let line = json!({ "op": "artifact", "at": io.now(), "id": id, "artifact": artifact_id });
    io.append_line(&jobs_ledger(base), &line.to_string());
    true
}

/// Settle a job. An illegal transition is refused. TS default `error = ""`: pass "".
pub fn finish_job(
    io: &mut impl JobIo,
    base: &str,
    id: &str,
    state: JobOutcome,
    error: &str,
) -> bool {
    let Some(cur) = find(io, base, id) else {
        return false;
    };
    if !can_transition(cur.state, state.into()) {
        return false;
    }
    let line = json!({
        "op": "finish",
        "at": io.now(),
        "id": id,
        "state": state,
        "error": slice_utf16(error, 500),
    });
    io.append_line(&jobs_ledger(base), &line.to_string());
    true
}

/// TS `{ ok: boolean; error?: string }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CancelResult {
    /// Whether the cancel request was recorded.
    pub ok: bool,
    /// Why it was refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Ask a running or queued job to stop. The state does not change here.
pub fn request_job_cancel(io: &mut impl JobIo, base: &str, id: &str) -> CancelResult {
    let Some(cur) = find(io, base, id) else {
        return CancelResult {
            ok: false,
            error: Some("That job is not in the ledger.".into()),
        };
    };
    if !matches!(
        cur.state,
        CreatorJobState::Queued | CreatorJobState::Running
    ) {
        let state = json!(cur.state);
        return CancelResult {
            ok: false,
            error: Some(format!(
                "That job already {}.",
                state.as_str().unwrap_or("")
            )),
        };
    }
    let line = json!({ "op": "cancel-request", "at": io.now(), "id": id });
    io.append_line(&jobs_ledger(base), &line.to_string());
    CancelResult {
        ok: true,
        error: None,
    }
}

/// The folded ledger under `base`, newest first.
pub fn list_jobs(io: &mut impl JobIo, base: &str) -> Vec<CreatorJob> {
    fold_jobs(&io.read_text(&jobs_ledger(base)))
}

/// Job counts by bucket (TS `jobStats`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobStats {
    /// All jobs.
    pub total: usize,
    /// Queued or running.
    pub active: usize,
    /// Done.
    pub done: usize,
    /// Failed.
    pub failed: usize,
    /// Refused.
    pub refused: usize,
}

/// Count jobs per bucket; cancelled jobs count only toward `total`.
pub fn job_stats(jobs: &[CreatorJob]) -> JobStats {
    let mut st = JobStats {
        total: jobs.len(),
        active: 0,
        done: 0,
        failed: 0,
        refused: 0,
    };
    for j in jobs {
        match j.state {
            CreatorJobState::Queued | CreatorJobState::Running => st.active += 1,
            CreatorJobState::Done => st.done += 1,
            CreatorJobState::Failed => st.failed += 1,
            CreatorJobState::Refused => st.refused += 1,
            CreatorJobState::Cancelled => {}
        }
    }
    st
}

/// How long a job took, or has been running. `None` when it never started.
pub fn job_duration_ms(job: &CreatorJob, now: i64) -> Option<i64> {
    let started = job.started_at?;
    Some((job.ended_at.unwrap_or(now) - started).max(0))
}

fn find(io: &mut impl JobIo, base: &str, id: &str) -> Option<CreatorJob> {
    fold_jobs(&io.read_text(&jobs_ledger(base)))
        .into_iter()
        .find(|j| j.id == id)
}
