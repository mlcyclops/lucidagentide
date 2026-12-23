// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_features::aos::{
    AosBudget, AosControl, AosGoal, AosGoalInput, AosHeartbeat, AosHeartbeatStatus, AosLaneInput,
    AosMark, AosSnapshot, AosTurn, add_task, aos_liveness, cancel_task, control, goal_progress,
    human_seconds, new_goal, parse_check_verdict, parse_goal, recover_tasks, set_criterion,
    set_task_check, spent_usd, task_turn_ended, tick, validate_goal_input, validate_task_input,
};
use serde_json::{Value, json};

use crate::check;

const T0: f64 = 1_000_000_000.0;

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().expect(k)
}

fn lanes(v: &Value) -> Vec<AosLaneInput> {
    let all = v.as_array().expect("lanes");
    all.iter()
        .map(|l| AosLaneInput {
            id: text(l, "id").to_owned(),
            name: text(l, "name").to_owned(),
            status: text(l, "status").to_owned(),
            busy: l["busy"].as_bool().expect("busy"),
            last_activity_at: l["lastActivityAt"].as_f64().expect("at"),
            cost: l["cost"].as_f64().expect("cost"),
        })
        .collect()
}

fn mark(v: &Value) -> AosMark {
    if v.as_bool().expect("a bool") {
        AosMark::Yes
    } else {
        AosMark::No
    }
}

/// One op; returns the refusal, what was dispatched, and the tick's own fields.
fn apply(
    goal: &mut Option<AosGoal>,
    hb: &mut AosHeartbeat,
    op: &Value,
) -> (Option<String>, Value, Option<(Value, bool)>) {
    let now = op["now"].as_f64().expect("now");
    let mut dispatch = Vec::new();
    let mut ticked = None;
    let done: Result<(), String> = match text(op, "kind") {
        "tick" => {
            let t = tick(goal.as_mut(), hb, &lanes(&op["lanes"]), now);
            *hb = t.heartbeat;
            dispatch = t.dispatch;
            ticked = Some((json!(t.agents), t.changed));
            Ok(())
        }
        "add" => validate_task_input(&op["raw"], goal.as_ref(), &["a", "b", "c"])
            .map(|input| add_task(goal.as_mut().expect("an open goal"), input, now)),
        "turn" => {
            if let Some(g) = goal.as_mut() {
                let turn = AosTurn::parse(text(op, "turn")).expect("a turn");
                let said = text(op, "text").to_owned();
                let outcome = if op["ok"] == true {
                    Ok(said)
                } else {
                    Err(said)
                };
                dispatch =
                    task_turn_ended(g, text(op, "taskId"), turn, &outcome, now).unwrap_or_default();
            }
            Ok(())
        }
        "check" => set_task_check(
            goal.as_mut(),
            text(op, "taskId"),
            text(op, "checkId"),
            mark(&op["passed"]),
            now,
        ),
        "cancelTask" => cancel_task(goal.as_mut(), text(op, "taskId"), now),
        "criterion" => {
            set_criterion(goal.as_mut(), text(op, "id"), mark(&op["met"]), now).map(drop)
        }
        "control" => {
            let action = AosControl::parse(text(op, "action")).expect("an action");
            control(goal, hb, action, now).map(drop)
        }
        _ => {
            if let Some(g) = goal.as_mut() {
                recover_tasks(g, now);
            }
            Ok(())
        }
    };
    (done.err(), json!(dispatch), ticked)
}

fn run_ops(i: &Value) -> Value {
    let budget = AosBudget {
        max_usd: i["budget"]["maxUsd"].as_f64().expect("maxUsd"),
        max_wall_clock_s: i["budget"]["maxWallClockS"].as_f64().expect("maxWall"),
    };
    let input = AosGoalInput {
        title: "ship it".to_owned(),
        criteria: vec!["tests pass".to_owned(), "notes written".to_owned()],
        budget,
    };
    let mut goal = Some(new_goal(
        input,
        "goal-1".to_owned(),
        &lanes(&i["lanes"]),
        T0,
    ));
    let mut hb = AosHeartbeat {
        seq: 0,
        ts: 0.0,
        interval_s: 10.0,
        status: AosHeartbeatStatus::Running,
        last_tick_ms: 0.0,
        consecutive_errors: 0,
    };
    let mut last = String::new();
    let out: Vec<Value> = i["ops"]
        .as_array()
        .expect("ops")
        .iter()
        .enumerate()
        .map(|(step, op)| {
            let (error, dispatch, ticked) = apply(&mut goal, &mut hb, op);
            let now = op["now"].as_f64().expect("now");
            let snapshot = AosSnapshot {
                spent_usd: goal.as_ref().map_or(0.0, spent_usd),
                elapsed_s: goal
                    .as_ref()
                    .map_or(0.0, |g| (now - g.created_at).max(0.0) / 1000.0),
                goal: goal.clone(),
                heartbeat: hb,
                agents: Vec::new(),
            };
            let text = goal.as_ref().map_or_else(String::new, |g| {
                let printed = if step == 0 {
                    serde_json::to_string_pretty(g)
                } else {
                    serde_json::to_string(g)
                };
                printed.expect("a goal serializes")
            });
            let file = if text == last {
                "same".to_owned()
            } else {
                text.clone()
            };
            last = text;
            let progress = goal_progress(&snapshot);
            let mut record = json!({ "file": file, "heartbeat": hb, "dispatch": dispatch, "error": error, "progress": progress });
            if let Some((agents, changed)) = ticked {
                record["agents"] = agents;
                record["changed"] = json!(changed);
            }
            record
        })
        .collect();
    json!(out)
}

pub(crate) fn run(m: &Value) {
    check(m, "runs", run_ops);
    check(m, "goal_input", |i| match validate_goal_input(i) {
        Ok(input) => json!({ "ok": true, "input": {
            "title": input.title,
            "criteria": input.criteria,
            "budget": input.budget,
        } }),
        Err(error) => json!({ "ok": false, "error": error }),
    });
    check(m, "verdict", |i| {
        let v = parse_check_verdict(i.as_str().expect("a reply"), &["k1", "k2"]);
        Value::Object(v.into_iter().map(|(id, v)| (id, json!(v))).collect())
    });
    check(m, "parse_goal", |i| {
        let goal = parse_goal(i.as_str().expect("a file"));
        json!(goal.map(|g| serde_json::to_string(&g).expect("a goal serializes")))
    });
    check(m, "clock", |i| {
        let s = i.as_f64().expect("seconds");
        json!([human_seconds(s), aos_liveness(s * 1000.0, 10.0).as_str()])
    });
}
