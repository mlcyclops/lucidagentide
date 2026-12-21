// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/creator_jobs.ts` (CREATOR-1, ADR-0292): the durable, append-only Creator job ledger.
//! Pure fold plus guarded operations over injected IO ([`JobIo`]).

use serde::{Deserialize, Serialize};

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
    let _ = base;
    todo!()
}

pub fn jobs_ledger(base: &str) -> String {
    let _ = base;
    todo!()
}

/// Bounded history: the newest N jobs are folded.
pub const JOB_HISTORY_MAX: usize = 200;

pub fn can_transition(from: CreatorJobState, to: CreatorJobState) -> bool {
    let _ = (from, to);
    todo!()
}

/// Fold the ledger into live jobs, newest first. Illegal transitions and torn lines are skipped.
pub fn fold_jobs(jsonl: &str) -> Vec<CreatorJob> {
    let _ = jsonl;
    todo!()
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
    let _ = (io, base, input);
    todo!()
}

pub fn start_job(
    io: &mut impl JobIo,
    base: &str,
    id: &str,
    admission: Option<&JobAdmissionSnapshot>,
) -> bool {
    let _ = (io, base, id, admission);
    todo!()
}

pub fn record_job_artifact(io: &mut impl JobIo, base: &str, id: &str, artifact_id: &str) -> bool {
    let _ = (io, base, id, artifact_id);
    todo!()
}

/// Settle a job. An illegal transition is refused. TS default `error = ""`: pass "".
pub fn finish_job(
    io: &mut impl JobIo,
    base: &str,
    id: &str,
    state: JobOutcome,
    error: &str,
) -> bool {
    let _ = (io, base, id, state, error);
    todo!()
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
    let _ = (io, base, id);
    todo!()
}

pub fn list_jobs(io: &mut impl JobIo, base: &str) -> Vec<CreatorJob> {
    let _ = (io, base);
    todo!()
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
    let _ = jobs;
    todo!()
}

/// How long a job took, or has been running. `None` when it never started.
pub fn job_duration_ms(job: &CreatorJob, now: i64) -> Option<i64> {
    let _ = (job, now);
    todo!()
}
