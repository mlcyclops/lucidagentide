// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

#![expect(
    clippy::assert_is_empty,
    reason = "the TS asserts emptiness directly (toEqual([]) / toBe(0)); kept 1:1 in the port test"
)]
#![expect(
    clippy::too_many_lines,
    reason = "one case-table test mirrors the TS differential driver"
)]
#![expect(
    clippy::unwrap_used,
    reason = "test code: a panic is the assertion, fixtures are known-good"
)]

use std::sync::{Arc, Mutex};

use lucid_base::health_watch::{
    CompactionWatch, HealthAction, HealthConfig, HealthEpisode, HealthInput, HealthVerdict,
    RecoverMark, RecoverMarker, ResumeInput, ResumeNoteInput, build_resume_note, health_label,
    health_verdict, new_episode, on_activity, on_probe, on_recover, resume_verdict,
};
use serde_json::{Value, json};

/// Inverse of `enc()` in `diff/cases/health_watch.ts`.
fn dec(v: &Value) -> f64 {
    match v {
        Value::String(s) => match s.as_str() {
            "NaN" => f64::NAN,
            "Infinity" => f64::INFINITY,
            "-Infinity" => f64::NEG_INFINITY,
            other => panic!("bad encoded number {other}"),
        },
        n => n.as_f64().expect("number"),
    }
}

fn enc(n: f64) -> Value {
    if n.is_finite() {
        json!(n)
    } else if n.is_nan() {
        json!("NaN")
    } else if n > 0.0 {
        json!("Infinity")
    } else {
        json!("-Infinity")
    }
}

/// Numbers compare by value (JSON 1 and 1.0 are the same number).
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(v, w)| same(v, w))
        }
        _ => a == b,
    }
}

fn dec_ep(v: &Value) -> HealthEpisode {
    HealthEpisode {
        probes: dec(&v["probes"]),
        recovers: dec(&v["recovers"]),
        started_at: dec(&v["startedAt"]),
        last_action_at: dec(&v["lastActionAt"]),
    }
}

fn enc_ep(e: &HealthEpisode) -> Value {
    json!({
        "probes": enc(e.probes),
        "recovers": enc(e.recovers),
        "startedAt": enc(e.started_at),
        "lastActionAt": enc(e.last_action_at),
    })
}

fn dec_action(s: &str) -> HealthAction {
    match s {
        "ok" => HealthAction::Ok,
        "quiet" => HealthAction::Quiet,
        "probe" => HealthAction::Probe,
        "recover" => HealthAction::Recover,
        other => panic!("bad action {other}"),
    }
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .expect("array")
        .iter()
        .map(|s| s.as_str().expect("string").to_string())
        .collect()
}

fn run_case(fn_name: &str, input: &Value) -> Value {
    match fn_name {
        "newEpisode" => enc_ep(&new_episode(dec(input))),
        "onActivity" | "onProbe" | "onRecover" => {
            let e = dec_ep(&input["episode"]);
            let now = dec(&input["now"]);
            let f: fn(&HealthEpisode, f64) -> HealthEpisode = match fn_name {
                "onActivity" => on_activity,
                "onProbe" => on_probe,
                _ => on_recover,
            };
            enc_ep(&f(&e, now))
        }
        "healthVerdict" => {
            let c = &input["cfg"];
            let cfg = HealthConfig {
                quiet_ms: dec(&c["quietMs"]),
                probe_ms: dec(&c["probeMs"]),
                recover_ms: dec(&c["recoverMs"]),
                max_probes: dec(&c["maxProbes"]),
                max_recovers: dec(&c["maxRecovers"]),
            };
            let i = HealthInput {
                busy: input["busy"].as_bool().unwrap(),
                dead: input["dead"].as_bool().unwrap(),
                last_activity_at: dec(&input["lastActivityAt"]),
                now: dec(&input["now"]),
                open_calls: dec(&input["openCalls"]),
                compacting: input["compacting"].as_bool().unwrap(),
                episode: dec_ep(&input["episode"]),
            };
            let v = health_verdict(&i, &cfg);
            json!({
                "action": v.action.as_str(),
                "silentMs": enc(v.silent_ms),
                "reason": v.reason,
                "label": health_label(&v),
            })
        }
        "healthLabel" => json!(health_label(&HealthVerdict {
            action: dec_action(input["action"].as_str().unwrap()),
            silent_ms: dec(&input["silentMs"]),
            reason: input["reason"].as_str().unwrap().to_string(),
        })),
        "resumeVerdict" => {
            let v = resume_verdict(&ResumeInput {
                recovered: input["recovered"].as_bool().unwrap(),
                session_alive: input["sessionAlive"].as_bool().unwrap(),
                resumes_so_far: dec(&input["resumesSoFar"]),
                max: (!input["max"].is_null()).then(|| dec(&input["max"])),
            });
            json!({ "resume": v.resume, "reason": v.reason })
        }
        "buildResumeNote" => json!(build_resume_note(&ResumeNoteInput {
            request: input["request"].as_str().unwrap().to_string(),
            progress: input["progress"].as_str().unwrap().to_string(),
            pending: strings(&input["pending"]),
            stalled_ms: dec(&input["stalledMs"]),
            attempt: dec(&input["attempt"]),
            max: dec(&input["max"]),
        })),
        "CompactionWatch" => {
            let now = Arc::new(Mutex::new(0.0_f64));
            let clock = Arc::clone(&now);
            let mut w = CompactionWatch::new(move || *clock.lock().expect("clock"));
            let mut out = Vec::new();
            for op in input.as_array().unwrap() {
                match op["t"].as_str().unwrap() {
                    "reset" => {
                        w.reset();
                        out.push(Value::Null);
                    }
                    "active" => {
                        *now.lock().expect("clock") = dec(&op["at"]);
                        out.push(json!(w.active()));
                    }
                    _ => {
                        *now.lock().expect("clock") = dec(&op["at"]);
                        out.push(json!(w.observe(
                            op["method"].as_str().unwrap(),
                            op["session"].as_str().unwrap(),
                            op["owner"].as_str(),
                        )));
                    }
                }
            }
            Value::Array(out)
        }
        "RecoverMarker" => {
            let mut r = RecoverMarker::new();
            let mut out = Vec::new();
            for op in input.as_array().unwrap() {
                match op["t"].as_str().unwrap() {
                    "set" => {
                        let m = &op["mark"];
                        r.set(RecoverMark {
                            reason: m["reason"].as_str().unwrap().to_string(),
                            at: dec(&m["at"]),
                            silent_ms: dec(&m["silentMs"]),
                            pending: strings(&m["pending"]),
                        });
                    }
                    "clear" => r.clear(),
                    _ => out.push(match r.take() {
                        None => Value::Null,
                        Some(m) => json!({
                            "reason": m.reason,
                            "at": m.at,
                            "silentMs": m.silent_ms,
                            "pending": m.pending,
                        }),
                    }),
                }
            }
            Value::Array(out)
        }
        other => panic!("unknown fn {other}"),
    }
}

#[test]
fn diff_health_watch() {
    let fixture = super::common::fixture();
    let cases = fixture["health_watch"]
        .as_array()
        .expect("health_watch cases");
    assert!(!cases.is_empty());
    for (n, case) in cases.iter().enumerate() {
        let fn_name = case["fn"].as_str().unwrap();
        let got = run_case(fn_name, &case["input"]);
        assert!(
            same(&got, &case["output"]),
            "case {n} {fn_name}: input {} expected {} got {got}",
            case["input"],
            case["output"],
        );
    }
}
