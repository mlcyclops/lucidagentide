// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_base::health_watch::HealthAction;
use lucid_features::call_pulse::{
    PulseEvidence, PulseLook, PulseProc, PulseTracker, SubagentSignal, WorkerProcs,
    stopped_call_note,
};
use lucid_features::turn_progress::{
    DurationHistory, LastHealth, ProgressInput, TurnSample, aged_progress, ledger_turns,
    progress_line, progress_view, whole_eta_phrase,
};
use lucid_session::turn_pending::PendingView;
use serde_json::{Value, json};

use crate::check;

struct Proc {
    pid: u32,
    name: String,
    started_at: Option<f64>,
    cpu_ms: Option<f64>,
    io_bytes: Option<f64>,
}

impl PulseProc for Proc {
    fn pid(&self) -> u32 {
        self.pid
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn started_at(&self) -> Option<f64> {
        self.started_at
    }
    fn cpu_ms(&self) -> Option<f64> {
        self.cpu_ms
    }
    fn io_bytes(&self) -> Option<f64> {
        self.io_bytes
    }
}

fn f(v: &Value) -> f64 {
    v.as_f64().expect("a number")
}

fn s(v: &Value) -> &str {
    v.as_str().expect("text")
}

fn list(v: &Value) -> &[Value] {
    v.as_array().expect("a list")
}

/// A whole number prints as `JSON.stringify` prints it.
fn n(x: f64) -> Value {
    if x.fract() == 0.0 {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "test values are small integers"
        )]
        let i = x as i64;
        json!(i)
    } else {
        json!(x)
    }
}

fn evidence(e: &PulseEvidence) -> Value {
    json!({
        "since": n(e.since),
        "sampledAt": n(e.sampled_at),
        "lastActiveAt": n(e.last_active_at),
        "measurable": e.measurable,
        "liveSubagents": e.live_subagents,
        "mover": e.mover,
        "callProcs": e.call_procs,
    })
}

/// Feeds the looks, returning the tracker and what it saw after each.
fn watch(looks: &Value) -> (PulseTracker, Vec<Value>) {
    let mut t = PulseTracker::default();
    let seen = list(looks)
        .iter()
        .map(|l| {
            let work = l["work"].as_object().map(|w| WorkerProcs {
                measurable: w["measurable"] == true,
                procs: list(&w["procs"])
                    .iter()
                    .map(|p| Proc {
                        pid: u32::try_from(p[0].as_u64().expect("pid")).expect("pid"),
                        name: s(&p[1]).to_owned(),
                        started_at: p[2].as_f64(),
                        cpu_ms: p[3].as_f64(),
                        io_bytes: p[4].as_f64(),
                    })
                    .collect(),
            });
            t.observe(&PulseLook {
                at: f(&l["at"]),
                work: work.as_ref(),
                call_started_at: f(&l["callStartedAt"]),
                subagent: SubagentSignal {
                    last_write_at: f(&l["lastWriteAt"]),
                    live: f(&l["live"]),
                },
            });
            t.evidence().map_or(Value::Null, evidence)
        })
        .collect();
    (t, seen)
}

fn view(i: &Value) -> Value {
    let h = &i["history"];
    let cap = usize::try_from(h["cap"].as_u64().expect("cap")).expect("cap");
    let mut history = DurationHistory::with_cap(cap);
    for t in list(&h["turns"]) {
        history.add_turn(s(&t[0]), f(&t[1]), s(&t[2]));
    }
    for t in list(&h["tools"]) {
        history.add_tool(s(&t[0]), f(&t[1]));
    }
    let (tracker, _) = watch(&i["looks"]);
    let p = &i["input"];
    let steps: Vec<PendingView> = list(&p["stepsOpen"])
        .iter()
        .map(|v| PendingView {
            label: s(&v["label"]).to_owned(),
            elapsed_ms: f(&v["elapsedMs"]),
        })
        .collect();
    let view = progress_view(&ProgressInput {
        busy: p["busy"] == true,
        compacting: p["compacting"] == true,
        dead: p["dead"] == true,
        started_at: p["startedAt"].as_f64(),
        last_activity_at: f(&p["lastActivityAt"]),
        steps_done: f(&p["stepsDone"]),
        steps_open: &steps,
        last_health: p["lastHealth"].as_object().map(|h| LastHealth {
            action: if h["action"] == "probe" {
                HealthAction::Probe
            } else {
                HealthAction::Recover
            },
            at: f(&h["at"]),
        }),
        model: s(&p["model"]),
        scope: p["scope"].as_str(),
        pulse: tracker.evidence(),
        now: f(&p["now"]),
        ..ProgressInput::new(&history)
    });
    let helpers: Vec<Option<f64>> = list(&i["helpers"]).iter().map(Value::as_f64).collect();
    let turn = (p["busy"] == true).then_some(&view.estimate);
    let samples: Vec<Value> = history
        .turn_samples(s(&p["model"]), s(&p["scope"]))
        .into_iter()
        .map(n)
        .collect();
    json!({
        "view": view,
        "line": progress_line(&view, false),
        "etaLine": progress_line(&view, true),
        "aged": aged_progress(&view, f(&i["age"])),
        "whole": whole_eta_phrase(turn, &helpers),
        "samples": samples,
    })
}

fn turn(t: &TurnSample) -> Value {
    json!({ "model": t.model, "totalMs": n(t.total_ms), "scope": t.scope })
}

pub(crate) fn run(m: &Value) {
    check(m, "pulse", |i| Value::Array(watch(i).1));
    check(m, "view", view);
    check(m, "ledger", |i| {
        let lines: Vec<&str> = list(i).iter().map(s).collect();
        Value::Array(ledger_turns(lines).map(|t| turn(&t)).collect())
    });
    check(m, "note", |i| json!(stopped_call_note("bash: x", f(i))));
}
