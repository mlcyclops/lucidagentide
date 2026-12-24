// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ported from `desktop/creator_jobs.test.ts`.
use std::collections::HashMap;

use lucid_media::creator_jobs::{
    CREATOR_JOB_KINDS, CREATOR_JOB_STATES, CreateJobInput, CreatorJobKind, CreatorJobState,
    JOB_HISTORY_MAX, JobAdmissionSnapshot, JobIo, JobOutcome, can_transition, create_job,
    finish_job, fold_jobs, job_duration_ms, job_stats, jobs_dir, jobs_ledger, list_jobs,
    record_job_artifact, request_job_cancel, start_job,
};
use serde_json::json;

const B: &str = "/creator";

struct FakeIo {
    seq: u32,
    clock: i64,
    raw: HashMap<String, String>,
    dirs: Vec<String>,
}

impl FakeIo {
    fn new() -> Self {
        FakeIo {
            seq: 0,
            clock: 1_700_000_000_000,
            raw: HashMap::new(),
            dirs: Vec::new(),
        }
    }
    fn ledger(&self) -> String {
        self.raw.get(&jobs_ledger(B)).cloned().unwrap_or_default()
    }
}

impl JobIo for FakeIo {
    fn ensure_dir(&mut self, dir: &str) {
        self.dirs.push(dir.to_string());
    }
    fn read_text(&mut self, path: &str) -> String {
        self.raw.get(path).cloned().unwrap_or_default()
    }
    fn append_line(&mut self, path: &str, line: &str) {
        let e = self.raw.entry(path.to_string()).or_default();
        e.push_str(line);
        e.push('\n');
    }
    fn now(&mut self) -> i64 {
        self.clock += 1000;
        self.clock
    }
    fn id(&mut self) -> String {
        self.seq += 1;
        format!("job{}", self.seq)
    }
}

fn admitted() -> JobAdmissionSnapshot {
    JobAdmissionSnapshot {
        ok: true,
        cpu_pct: Some(22.0),
        mem_pct: Some(40.0),
        gpu_pct: Some(15.0),
        vram_pct: Some(30.0),
        gpu_evidence_missing: false,
        reason: String::new(),
    }
}

fn refused_admission() -> JobAdmissionSnapshot {
    JobAdmissionSnapshot {
        ok: false,
        cpu_pct: Some(97.0),
        mem_pct: Some(94.0),
        gpu_pct: None,
        vram_pct: None,
        gpu_evidence_missing: true,
        reason: "system memory has been at 94% for 42s".into(),
    }
}

fn input(kind: CreatorJobKind, label: &str) -> CreateJobInput {
    CreateJobInput {
        kind,
        label: label.into(),
        provider: None,
        admission: None,
    }
}

// ---- the job state machine (CREATOR-1, ADR-0292) ----

#[test]
fn ts_creator_jobs_only_legal_transitions_exist_and_a_settled_job_is_final() {
    use CreatorJobState::*;
    assert!(can_transition(Queued, Running));
    assert!(can_transition(Running, Done));
    assert!(can_transition(Running, Cancelled));
    assert!(!can_transition(Queued, Done)); // a job cannot finish without running
    assert!(!can_transition(Done, Running));
    assert!(!can_transition(Failed, Done));
    assert!(!can_transition(Refused, Running));
}

#[test]
fn ts_creator_jobs_a_job_runs_records_artifacts_and_settles_with_a_duration() {
    let mut io = FakeIo::new();
    let job = create_job(
        &mut io,
        B,
        &CreateJobInput {
            kind: CreatorJobKind::Image,
            label: "neon alley".into(),
            provider: Some("comfyui".into()),
            admission: Some(admitted()),
        },
    );
    assert_eq!(job.state, CreatorJobState::Queued);
    assert!(start_job(&mut io, B, &job.id, Some(&admitted())));
    assert!(record_job_artifact(&mut io, B, &job.id, "art_1"));
    assert!(record_job_artifact(&mut io, B, &job.id, "art_2"));
    assert!(finish_job(&mut io, B, &job.id, JobOutcome::Done, ""));
    let settled = list_jobs(&mut io, B).into_iter().next().unwrap();
    assert_eq!(settled.state, CreatorJobState::Done);
    assert_eq!(settled.provider, "comfyui");
    assert_eq!(settled.label, "neon alley");
    assert_eq!(
        settled.artifacts,
        vec!["art_1".to_string(), "art_2".to_string()]
    );
    assert!(job_duration_ms(&settled, 0).unwrap() > 0);
}

#[test]
fn ts_creator_jobs_the_admission_snapshot_is_recorded_so_why_did_this_run_is_answerable_later() {
    let mut io = FakeIo::new();
    let job = create_job(
        &mut io,
        B,
        &CreateJobInput {
            kind: CreatorJobKind::Gif,
            label: "walk cycle".into(),
            provider: None,
            admission: Some(admitted()),
        },
    );
    start_job(&mut io, B, &job.id, Some(&admitted()));
    let live = list_jobs(&mut io, B).into_iter().next().unwrap();
    let adm = live.admission.unwrap();
    assert!(adm.ok);
    assert_eq!(adm.cpu_pct, Some(22.0));
    assert_eq!(adm.gpu_pct, Some(15.0));
}

#[test]
fn ts_creator_jobs_a_refused_admission_is_written_as_a_job_not_silently_dropped() {
    let mut io = FakeIo::new();
    let job = create_job(
        &mut io,
        B,
        &CreateJobInput {
            kind: CreatorJobKind::Render,
            label: "a diffusion batch".into(),
            provider: None,
            admission: Some(refused_admission()),
        },
    );
    assert_eq!(job.state, CreatorJobState::Refused);
    assert!(job.error.contains("94% for 42s"));
    assert!(job.ended_at.is_some());
    assert!(!start_job(&mut io, B, &job.id, None)); // a refusal cannot be started
    assert_eq!(list_jobs(&mut io, B)[0].state, CreatorJobState::Refused);
}

#[test]
fn ts_creator_jobs_a_late_runner_cannot_overwrite_a_settled_outcome() {
    let mut io = FakeIo::new();
    let job = create_job(&mut io, B, &input(CreatorJobKind::Sheet, "sprite"));
    start_job(&mut io, B, &job.id, None);
    assert!(finish_job(
        &mut io,
        B,
        &job.id,
        JobOutcome::Failed,
        "encoder said no"
    ));
    assert!(!finish_job(&mut io, B, &job.id, JobOutcome::Done, ""));
    let j = list_jobs(&mut io, B).into_iter().next().unwrap();
    assert_eq!(j.state, CreatorJobState::Failed);
    assert_eq!(j.error, "encoder said no");
}

#[test]
fn ts_creator_jobs_cancel_is_a_request_the_state_changes_only_when_the_runner_confirms() {
    let mut io = FakeIo::new();
    let job = create_job(&mut io, B, &input(CreatorJobKind::Image, "slow render"));
    start_job(&mut io, B, &job.id, None);
    assert!(request_job_cancel(&mut io, B, &job.id).ok);
    let mid = list_jobs(&mut io, B).into_iter().next().unwrap();
    assert!(mid.cancel_requested);
    assert_eq!(mid.state, CreatorJobState::Running); // NOT cancelled yet
    assert!(finish_job(&mut io, B, &job.id, JobOutcome::Cancelled, ""));
    assert_eq!(list_jobs(&mut io, B)[0].state, CreatorJobState::Cancelled);
    assert!(
        request_job_cancel(&mut io, B, &job.id)
            .error
            .unwrap()
            .contains("already cancelled")
    );
    assert!(
        request_job_cancel(&mut io, B, "ghost")
            .error
            .unwrap()
            .contains("not in the ledger")
    );
}

#[test]
fn ts_creator_jobs_a_queued_job_can_be_cancelled_before_it_ever_starts() {
    let mut io = FakeIo::new();
    let job = create_job(&mut io, B, &input(CreatorJobKind::Build, "cook"));
    assert!(request_job_cancel(&mut io, B, &job.id).ok);
    assert!(finish_job(&mut io, B, &job.id, JobOutcome::Cancelled, ""));
    assert_eq!(list_jobs(&mut io, B)[0].state, CreatorJobState::Cancelled);
}

// ---- the ledger is append-only and damage-tolerant ----

#[test]
fn ts_creator_jobs_a_torn_tail_or_an_unknown_op_costs_one_record_never_the_ledger() {
    let mut io = FakeIo::new();
    let a = create_job(&mut io, B, &input(CreatorJobKind::Image, "one"));
    create_job(&mut io, B, &input(CreatorJobKind::Gif, "two"));
    let mut text = io.ledger();
    text.push_str("{\"op\":\"create\",\"at\":1,\"id\":\"x\",\"jo\n");
    text.push_str("{\"op\":\"frobnicate\",\"at\":2,\"id\":\"y\"}\n");
    text.push_str("garbage\n");
    let folded = fold_jobs(&text);
    assert_eq!(folded.len(), 2);
    assert!(folded.iter().any(|j| j.id == a.id));
}

#[test]
fn ts_creator_jobs_an_op_for_an_unknown_job_id_is_ignored() {
    assert_eq!(
        fold_jobs("{\"op\":\"start\",\"at\":1,\"id\":\"ghost\"}"),
        vec![]
    );
    assert_eq!(fold_jobs(""), vec![]);
}

#[test]
fn ts_creator_jobs_an_illegal_transition_in_the_ledger_is_skipped_on_fold_not_applied() {
    let mut io = FakeIo::new();
    let job = create_job(&mut io, B, &input(CreatorJobKind::Image, "one"));
    // Two finishes, hand-appended: only the first can win.
    let l = jobs_ledger(B);
    io.append_line(
        &l,
        &json!({"op": "start", "at": 2, "id": job.id}).to_string(),
    );
    io.append_line(
        &l,
        &json!({"op": "finish", "at": 3, "id": job.id, "state": "done"}).to_string(),
    );
    io.append_line(
        &l,
        &json!({"op": "finish", "at": 4, "id": job.id, "state": "failed", "error": "late"})
            .to_string(),
    );
    let j = fold_jobs(&io.ledger()).into_iter().next().unwrap();
    assert_eq!(j.state, CreatorJobState::Done);
    assert_eq!(j.error, "");
}

#[test]
fn ts_creator_jobs_history_is_bounded_and_newest_first() {
    let mut io = FakeIo::new();
    for i in 0..JOB_HISTORY_MAX + 25 {
        create_job(
            &mut io,
            B,
            &input(CreatorJobKind::Image, &format!("job {i}")),
        );
    }
    let jobs = list_jobs(&mut io, B);
    assert_eq!(jobs.len(), JOB_HISTORY_MAX);
    assert_eq!(jobs[0].label, format!("job {}", JOB_HISTORY_MAX + 24));
}

#[test]
fn ts_creator_jobs_stats_separate_active_work_from_settled_outcomes() {
    let mut io = FakeIo::new();
    let running = create_job(&mut io, B, &input(CreatorJobKind::Image, "live"));
    start_job(&mut io, B, &running.id, None);
    let ok_job = create_job(&mut io, B, &input(CreatorJobKind::Gif, "ok"));
    start_job(&mut io, B, &ok_job.id, None);
    finish_job(&mut io, B, &ok_job.id, JobOutcome::Done, "");
    let bad_job = create_job(&mut io, B, &input(CreatorJobKind::Sheet, "bad"));
    start_job(&mut io, B, &bad_job.id, None);
    finish_job(&mut io, B, &bad_job.id, JobOutcome::Failed, "nope");
    create_job(
        &mut io,
        B,
        &CreateJobInput {
            kind: CreatorJobKind::Render,
            label: "refused".into(),
            provider: None,
            admission: Some(refused_admission()),
        },
    );
    let s = job_stats(&list_jobs(&mut io, B));
    assert_eq!(
        (s.total, s.active, s.done, s.failed, s.refused),
        (4, 1, 1, 1, 1)
    );
}

#[test]
fn ts_creator_jobs_duration_is_null_until_a_job_starts_and_freezes_when_it_ends() {
    let mut io = FakeIo::new();
    let job = create_job(&mut io, B, &input(CreatorJobKind::Image, "x"));
    assert_eq!(
        job_duration_ms(&list_jobs(&mut io, B)[0], 9_999_999_999_999),
        None
    );
    start_job(&mut io, B, &job.id, None);
    let live = list_jobs(&mut io, B).into_iter().next().unwrap();
    assert_eq!(
        job_duration_ms(&live, live.started_at.unwrap() + 5000),
        Some(5000)
    );
    finish_job(&mut io, B, &job.id, JobOutcome::Done, "");
    let settled = list_jobs(&mut io, B).into_iter().next().unwrap();
    assert_eq!(
        job_duration_ms(&settled, 9_999_999_999_999),
        Some(settled.ended_at.unwrap() - settled.started_at.unwrap())
    );
}

// ---- characterization: observable behavior without a TS test ----

#[test]
fn char_creator_jobs_paths_collapse_repeated_slashes() {
    assert_eq!(jobs_dir("/creator"), "/creator/jobs");
    assert_eq!(jobs_ledger("/creator"), "/creator/jobs/jobs.jsonl");
    assert_eq!(jobs_dir("/creator/"), "/creator/jobs");
    assert_eq!(jobs_dir(""), "/jobs");
    assert_eq!(jobs_ledger("a//b"), "a/b/jobs/jobs.jsonl");
}

#[test]
fn char_creator_jobs_full_transition_table() {
    use CreatorJobState::*;
    let legal = [
        (Queued, Running),
        (Queued, Cancelled),
        (Queued, Failed),
        (Queued, Refused),
        (Running, Done),
        (Running, Failed),
        (Running, Cancelled),
    ];
    for from in CREATOR_JOB_STATES {
        for to in CREATOR_JOB_STATES {
            assert_eq!(
                can_transition(from, to),
                legal.contains(&(from, to)),
                "{from:?} -> {to:?}"
            );
        }
    }
    assert_eq!(CREATOR_JOB_KINDS.len(), 9);
}

#[test]
fn char_creator_jobs_create_writes_ensure_dir_and_a_create_record() {
    let mut io = FakeIo::new();
    let job = create_job(&mut io, B, &input(CreatorJobKind::Probe, "p"));
    assert_eq!(io.dirs, vec![jobs_dir(B)]);
    assert_eq!(job.id, "job1");
    assert_eq!(job.provider, "local"); // default provider
    assert_eq!(job.created_at, 1_700_000_001_000);
    assert_eq!(job.started_at, None);
    assert_eq!(job.ended_at, None);
    assert!(job.admission.is_none());
    let line = io.ledger();
    let rec: serde_json::Value = serde_json::from_str(line.trim_end()).unwrap();
    assert_eq!(rec["op"], "create");
    assert_eq!(rec["id"], "job1");
    assert_eq!(rec["at"], 1_700_000_001_000_i64);
    assert_eq!(rec["job"]["kind"], "probe");
    assert_eq!(rec["job"]["state"], "queued");
    assert!(rec["job"]["admission"].is_null());
    assert_eq!(rec["job"]["artifacts"], json!([]));
}

#[test]
fn char_creator_jobs_label_provider_and_error_are_clamped_in_utf16_units() {
    let mut io = FakeIo::new();
    let job = create_job(
        &mut io,
        B,
        &CreateJobInput {
            kind: CreatorJobKind::Image,
            label: "\u{1F600}".repeat(101), // 202 UTF-16 units
            provider: Some("p".repeat(50)),
            admission: None,
        },
    );
    assert_eq!(job.label, "\u{1F600}".repeat(100));
    assert_eq!(job.provider, "p".repeat(40));
    start_job(&mut io, B, &job.id, None);
    assert!(finish_job(
        &mut io,
        B,
        &job.id,
        JobOutcome::Failed,
        &"e".repeat(600)
    ));
    assert_eq!(list_jobs(&mut io, B)[0].error, "e".repeat(500));
}

#[test]
fn char_creator_jobs_start_without_admission_keeps_the_create_snapshot_and_omits_the_key() {
    let mut io = FakeIo::new();
    let job = create_job(
        &mut io,
        B,
        &CreateJobInput {
            kind: CreatorJobKind::Image,
            label: "x".into(),
            provider: None,
            admission: Some(admitted()),
        },
    );
    assert!(start_job(&mut io, B, &job.id, None));
    let last = io.ledger().lines().last().unwrap().to_string();
    let rec: serde_json::Value = serde_json::from_str(&last).unwrap();
    assert_eq!(rec["op"], "start");
    assert!(
        rec.get("admission").is_none(),
        "undefined admission must be omitted: {last}"
    );
    assert_eq!(list_jobs(&mut io, B)[0].admission, Some(admitted()));
}

#[test]
fn char_creator_jobs_artifact_guards() {
    let mut io = FakeIo::new();
    let job = create_job(&mut io, B, &input(CreatorJobKind::Image, "x"));
    assert!(!record_job_artifact(&mut io, B, &job.id, ""));
    assert!(!record_job_artifact(&mut io, B, "ghost", "a"));
    // No state check: a queued job can record an artifact.
    assert!(record_job_artifact(&mut io, B, &job.id, "a"));
    assert_eq!(list_jobs(&mut io, B)[0].artifacts, vec!["a".to_string()]);
}

#[test]
fn char_creator_jobs_finish_and_start_refuse_unknown_and_illegal() {
    let mut io = FakeIo::new();
    assert!(!start_job(&mut io, B, "ghost", None));
    assert!(!finish_job(&mut io, B, "ghost", JobOutcome::Done, ""));
    let job = create_job(&mut io, B, &input(CreatorJobKind::Image, "x"));
    assert!(!finish_job(&mut io, B, &job.id, JobOutcome::Done, "")); // queued -> done is illegal
    assert!(finish_job(&mut io, B, &job.id, JobOutcome::Failed, "boom")); // queued -> failed is legal
    assert!(!start_job(&mut io, B, &job.id, None));
    let r = request_job_cancel(&mut io, B, &job.id);
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("That job already failed."));
    assert_eq!(
        request_job_cancel(&mut io, B, "ghost").error.as_deref(),
        Some("That job is not in the ledger.")
    );
}

#[test]
fn char_creator_jobs_fold_cancel_request_applies_even_to_a_settled_job() {
    let mut io = FakeIo::new();
    let job = create_job(&mut io, B, &input(CreatorJobKind::Image, "x"));
    io.append_line(
        &jobs_ledger(B),
        &json!({"op": "finish", "at": 5, "id": job.id, "state": "failed"}).to_string(),
    );
    io.append_line(
        &jobs_ledger(B),
        &json!({"op": "cancel-request", "at": 6, "id": job.id}).to_string(),
    );
    let j = fold_jobs(&io.ledger()).into_iter().next().unwrap();
    assert_eq!(j.state, CreatorJobState::Failed);
    assert_eq!(j.ended_at, Some(5));
    assert_eq!(j.error, ""); // missing error folds to ""
    assert!(j.cancel_requested);
}

#[test]
fn char_creator_jobs_fold_recreate_replaces_and_equal_created_at_keeps_insertion_order() {
    let a = json!({"id": "a", "kind": "image", "state": "queued", "label": "A", "provider": "local", "createdAt": 10,
        "startedAt": null, "endedAt": null, "cancelRequested": false, "error": "", "artifacts": [], "admission": null});
    let mut b = a.clone();
    b["id"] = json!("b");
    b["label"] = json!("B");
    let mut a2 = a.clone();
    a2["label"] = json!("A2");
    let text = [
        json!({"op": "create", "at": 1, "id": "a", "job": a}),
        json!({"op": "create", "at": 2, "id": "b", "job": b}),
        json!({"op": "create", "at": 3, "id": "a", "job": a2}),
    ]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    let jobs = fold_jobs(&text);
    let labels: Vec<_> = jobs.iter().map(|j| j.label.as_str()).collect();
    assert_eq!(labels, vec!["A2", "B"]);
}

#[test]
fn char_creator_jobs_duration_clamps_to_zero_when_now_precedes_start() {
    let mut io = FakeIo::new();
    let job = create_job(&mut io, B, &input(CreatorJobKind::Image, "x"));
    start_job(&mut io, B, &job.id, None);
    let live = list_jobs(&mut io, B).into_iter().next().unwrap();
    assert_eq!(job_duration_ms(&live, 0), Some(0));
}

#[test]
fn char_creator_jobs_a_title_cut_through_an_emoji_keeps_the_job() {
    // JSON.stringify writes half an emoji as a lone surrogate escape; JSON.parse reads it back.
    let mut io = FakeIo::new();
    let job = create_job(&mut io, B, &input(CreatorJobKind::Image, "one"));
    let ledger = io
        .ledger()
        .replace("\"label\":\"one\"", r#""label":"one \ud83d""#);
    let folded = fold_jobs(&ledger);
    assert_eq!(folded.len(), 1);
    assert_eq!(folded[0].id, job.id);
    assert_eq!(folded[0].label, "one \u{fffd}");
}
