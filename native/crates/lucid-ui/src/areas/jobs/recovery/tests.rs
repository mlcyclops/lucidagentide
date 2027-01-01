// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! [`super::machine`] against the TS goldens (`native/fixtures/lucid-ui/jobs/recovery/machine.json`,
//! written by `export.ts` from `recovery_supervisor.ts` itself).

use super::machine::{
    Action, DoneHow, EngineProbe, GiveUpReason, IncidentKind, IncidentOutcome, Remedy, Run,
    StartOpts, Trigger, done_text, give_up_text, incident_headline, incident_list, is_incident_id,
    is_incident_issue_url, may_start_run, probe_from, progress_text,
};
use serde_json::{Value as Json, json};

const MACHINE: &str =
    include_str!("../../../../../../fixtures/lucid-ui/jobs/recovery/machine.json");

fn all() -> Json {
    serde_json::from_str(MACHINE).expect("machine.json parses")
}

fn cases(name: &str) -> Vec<(Vec<Json>, Json)> {
    let list = all()[name].as_array().cloned().expect("cases");
    assert!(!list.is_empty(), "{name} has cases");
    list.into_iter()
        .map(|c| {
            (
                c["args"].as_array().cloned().expect("args"),
                c["output"].clone(),
            )
        })
        .collect()
}

fn s(v: &Json) -> &str {
    v.as_str().expect("string")
}

fn how(v: &str) -> DoneHow {
    match v {
        "reattached" => DoneHow::Reattached,
        "resynced" => DoneHow::Resynced,
        "agent-recovered" => DoneHow::AgentRecovered,
        "engine-restarted" => DoneHow::EngineRestarted,
        "engine-ready" => DoneHow::EngineReady,
        o => panic!("how {o}"),
    }
}

fn reason(v: &str) -> GiveUpReason {
    match v {
        "engine-unreachable" => GiveUpReason::EngineUnreachable,
        "engine-not-restarted" => GiveUpReason::EngineNotRestarted,
        "agent-not-recovered" => GiveUpReason::AgentNotRecovered,
        "turn-unreachable" => GiveUpReason::TurnUnreachable,
        "resync-failed" => GiveUpReason::ResyncFailed,
        "out-of-time" => GiveUpReason::OutOfTime,
        o => panic!("reason {o}"),
    }
}

fn action(v: &Json) -> Action {
    match s(&v["type"]) {
        "probe" => Action::Probe {
            delay_ms: v["delayMs"].as_i64().expect("delay"),
        },
        "reattach" => Action::Reattach,
        "recover-agent" => Action::RecoverAgent,
        "restart-engine" => Action::RestartEngine,
        "resync" => Action::Resync,
        "done" => Action::Done(how(s(&v["how"]))),
        "give-up" => Action::GiveUp {
            reason: reason(s(&v["reason"])),
            detail: v["detail"].as_str().map(str::to_owned),
        },
        o => panic!("action {o}"),
    }
}

fn probe(v: &Json) -> EngineProbe {
    EngineProbe {
        engine_reachable: v["engineReachable"].as_bool().expect("reachable"),
        turn_running: v["turnRunning"].as_bool(),
        master_dead: v["masterDead"].as_bool().expect("dead"),
        exhausted: v["exhausted"].as_bool().expect("exhausted"),
    }
}

#[test]
fn headlines_match_ts() {
    for (a, out) in cases("incident_headline") {
        let k = IncidentKind::parse(s(&a[0])).expect("kind");
        let o = IncidentOutcome::parse(s(&a[1])).expect("outcome");
        assert_eq!(incident_headline(k, o), s(&out), "{a:?}");
    }
}

#[test]
fn notice_texts_match_ts() {
    for (a, out) in cases("progress_text") {
        assert_eq!(progress_text(&action(&a[0])), s(&out), "{a:?}");
    }
    for (a, out) in cases("done_text") {
        assert_eq!(done_text(how(s(&a[0]))), s(&out), "{a:?}");
    }
    for (a, out) in cases("give_up_text") {
        assert_eq!(
            give_up_text(reason(s(&a[0])), a[1].as_str()),
            s(&out),
            "{a:?}"
        );
    }
}

#[test]
fn issue_url_guard_matches_ts() {
    for (a, out) in cases("is_incident_issue_url") {
        assert_eq!(
            is_incident_issue_url(s(&a[0])),
            out.as_bool().expect("bool"),
            "{a:?}"
        );
    }
}

#[test]
fn incident_shapes_match_ts() {
    for (a, out) in cases("is_incident_id") {
        assert_eq!(
            is_incident_id(s(&a[0])),
            out.as_bool().expect("bool"),
            "{a:?}"
        );
    }
    for (a, out) in cases("incident_list") {
        let ids: Vec<_> = incident_list(&a[0]).into_iter().map(|i| i.id).collect();
        let want: Vec<_> = out
            .as_array()
            .expect("list")
            .iter()
            .map(|i| s(&i["id"]).to_owned())
            .collect();
        assert_eq!(ids, want, "{a:?}");
    }
}

#[test]
fn run_budget_matches_ts() {
    for (a, out) in cases("may_start_run") {
        let starts: Vec<i64> = a[0]
            .as_array()
            .expect("starts")
            .iter()
            .map(|t| t.as_i64().expect("t"))
            .collect();
        assert_eq!(
            may_start_run(&starts, a[1].as_i64().expect("now")),
            out.as_bool().expect("bool"),
            "{a:?}"
        );
    }
}

#[test]
fn probe_mapping_matches_ts() {
    for (a, out) in cases("probe_from") {
        let (h, st) = (&a[0], &a[1]);
        // The Engine trait reports any HTTP error as a failed call, so "reached but not ok"
        // is not representable (PORTING.md, quirks kept).
        if st["reached"] == json!(true) && st["ok"] == json!(false) {
            continue;
        }
        let read = |r: &Json| (r["reached"] == json!(true)).then(|| r["data"].clone());
        let (hd, sd) = (read(h), read(st));
        assert_eq!(probe_from(hd.as_ref(), sd.as_ref()), probe(&out), "{a:?}");
    }
}

#[test]
fn runs_replay_like_ts() {
    let all = all();
    let runs = all["runs"].as_array().expect("runs");
    assert!(runs.len() > 15, "scenarios");
    for sc in runs {
        let trigger = match (
            s(&sc["trigger"]["kind"]),
            sc["trigger"]["state"].as_str(),
            sc["trigger"]["reason"].as_str(),
        ) {
            ("connection", Some("reconnecting"), _) => Trigger::Reconnecting,
            ("connection", _, _) => Trigger::ConnectionFailed,
            (_, _, Some("already-running")) => Trigger::SendAlreadyRunning,
            _ => Trigger::SendUnreachable,
        };
        let used = sc["engineRestartUsed"].as_bool().unwrap_or(false);
        let want = sc["actions"].as_array().expect("actions");
        let (mut run, first) = Run::start(
            trigger,
            StartOpts {
                waiting: sc["waiting"] == json!(true),
                engine_restart_used: used,
            },
        );
        let mut got = vec![first];
        for e in sc["events"].as_array().expect("events") {
            let (r, x) = if let Some(p) = e.get("probe") {
                run.after_probe(probe(p))
            } else {
                let r = &e["remedy"];
                let ok = r["ok"] == json!(true);
                run.after_remedy(match s(&r["action"]) {
                    "reattach" => Remedy::Reattach(ok),
                    "recover-agent" => Remedy::RecoverAgent(ok),
                    "resync" => Remedy::Resync(ok),
                    _ => Remedy::RestartEngine {
                        ok,
                        reason: r["reason"].as_str().map(str::to_owned),
                    },
                })
            };
            run = r;
            got.push(x);
        }
        let want: Vec<_> = want.iter().map(action).collect();
        assert_eq!(got, want, "{sc}");
    }
}
