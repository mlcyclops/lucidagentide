// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/creator_jobs.ts` (CREATOR-1, ADR-0292): the durable, append-only Creator job ledger.
//! Pure fold plus guarded operations over injected IO ([`JobIo`]).

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CreatorJobKind {
    Probe,
    Image,
    Sheet,
    Gif,
    Meme,
    Render,
    Build,
    Test,
    Align,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CreatorJobState {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
    Refused,
}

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
pub enum JobOutcome {
    Done,
    Failed,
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
    pub ok: bool,
    pub cpu_pct: Option<f64>,
    pub mem_pct: Option<f64>,
    pub gpu_pct: Option<f64>,
    pub vram_pct: Option<f64>,
    pub gpu_evidence_missing: bool,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorJob {
    pub id: String,
    pub kind: CreatorJobKind,
    pub state: CreatorJobState,
    pub label: String,
    pub provider: String,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub cancel_requested: bool,
    pub error: String,
    /// TS folds `job.artifacts ?? []`, so a missing array is tolerated.
    #[serde(default)]
    pub artifacts: Vec<String>,
    pub admission: Option<JobAdmissionSnapshot>,
}

/// Injected IO. `read_text` returns "" when the file does not exist.
pub trait JobIo {
    fn ensure_dir(&mut self, dir: &str);
    fn read_text(&mut self, path: &str) -> String;
    fn append_line(&mut self, path: &str, line: &str);
    fn now(&mut self) -> i64;
    fn id(&mut self) -> String;
}

pub fn jobs_dir(base: &str) -> String {
    join(&[base, "jobs"])
}

pub fn jobs_ledger(base: &str) -> String {
    join(&[&jobs_dir(base), "jobs.jsonl"])
}

/// Bounded history: the newest N jobs are folded.
pub const JOB_HISTORY_MAX: usize = 200;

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
        let Ok(rec) = serde_json::from_str::<Value>(raw) else {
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateJobInput {
    pub kind: CreatorJobKind,
    pub label: String,
    #[serde(default)]
    pub provider: Option<String>,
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
    pub ok: bool,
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

pub fn list_jobs(io: &mut impl JobIo, base: &str) -> Vec<CreatorJob> {
    fold_jobs(&io.read_text(&jobs_ledger(base)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobStats {
    pub total: usize,
    pub active: usize,
    pub done: usize,
    pub failed: usize,
    pub refused: usize,
}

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

/// TS `parts.join("/")` then collapse runs of `/`.
fn join(parts: &[&str]) -> String {
    let joined = parts.join("/");
    let mut out = String::with_capacity(joined.len());
    for c in joined.chars() {
        if c == '/' && out.ends_with('/') {
            continue;
        }
        out.push(c);
    }
    out
}

/// JS `s.slice(0, max)` in UTF-16 units; a surrogate pair split at the boundary drops its dangling half.
fn slice_utf16(s: &str, max: usize) -> String {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        n += c.len_utf16();
        if n > max {
            return s[..i].to_string();
        }
    }
    s.to_string()
}

fn find(io: &mut impl JobIo, base: &str, id: &str) -> Option<CreatorJob> {
    fold_jobs(&io.read_text(&jobs_ledger(base)))
        .into_iter()
        .find(|j| j.id == id)
}
