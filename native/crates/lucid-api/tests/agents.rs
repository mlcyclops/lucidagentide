// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `agents` route family against the in-process fake engine.

#[allow(
    dead_code,
    clippy::allow_attributes,
    reason = "shared fake engine; each test binary uses part of it"
)]
mod support;

use lucid_api::agents::{
    Approval, AutomationSpec, Cadence, EvalReportTurn, EvalTool, FolderChangeRequest, FolderMode,
    GoalDial, GoalOpts, JudgmentMode, RemoteAgentEntry, RiskTier, Switch, UserCommand,
};
use lucid_api::{ApiError, CancellationToken, ChatEvent, Client};
use serde_json::{Value, json};
use support::{Reply, Server, Step};

fn client(s: &Server) -> Client {
    Client::new(s.port, "t0k3n").expect("client")
}

fn ok(data: &Value) -> Reply {
    Reply::Json(200, json!({ "ok": true, "data": data }))
}

/// An engine that answers every request with `reply`.
async fn fixed(reply: Reply) -> Server {
    Server::start(move |_| reply.clone()).await
}

fn last(s: &Server) -> (String, String, Value) {
    let seen = s.seen.lock().expect("seen");
    let r = seen.last().expect("a request");
    assert!(r.allowed, "the origin guard refused the request");
    (r.method.clone(), r.path.clone(), r.body.clone())
}

fn sent(method: &str, path: &str, body: Value) -> (String, String, Value) {
    (method.to_owned(), path.to_owned(), body)
}

#[tokio::test]
async fn folder_change_surfaces_the_refusal_and_sends_the_whole_request() {
    let s = fixed(Reply::Json(
        200,
        json!({ "ok": false, "error": "a drive or disk root" }),
    ))
    .await;
    let req = FolderChangeRequest::new("/a", "/", FolderMode::Move);
    let err = client(&s).agent_folder_change(&req).await;
    assert!(
        matches!(&err, Err(ApiError::Refused(e)) if e == "a drive or disk root"),
        "{err:?}"
    );
    assert_eq!(
        last(&s),
        sent(
            "POST",
            "/api/agents/folder",
            json!({ "from": "/a", "to": "/", "mode": "move", "rewrite": true })
        )
    );
}

#[tokio::test]
async fn folder_change_and_progress_decode() {
    let s = Server::start(|r| {
        if r.path == "/api/agents/folder" {
            ok(&json!({
                "path": "/b", "mode": "copy", "files": ["AGENTS.md"], "unchanged": [], "worktrees": null,
                "removedOld": false, "mainMoved": false, "jobsMoved": 1, "sessionsMoved": 2
            }))
        } else {
            ok(&json!([{
                "from": "/a", "to": "/b", "mode": "teleport", "phase": "copying", "files": 1, "bytes": 2,
                "totalFiles": 3, "totalBytes": 4, "cancellable": true
            }]))
        }
    })
    .await;
    let c = client(&s);
    let view = c
        .agent_folder_change(&FolderChangeRequest::new("/a", "/b", FolderMode::Copy))
        .await
        .expect("view");
    assert_eq!((view.mode, view.sessions_moved), (FolderMode::Copy, 2));
    let p = c.agent_folder_progress().await.expect("ok").expect("list");
    assert_eq!((p[0].mode, p[0].total_bytes), (FolderMode::Unknown, 4));
}

#[tokio::test]
async fn query_strings_are_encoded_and_fields_unwrapped() {
    let s = fixed(ok(
        &json!({ "spec": { "spec_id": "a b", "extra": 1 }, "trace": null }),
    ))
    .await;
    let c = client(&s);
    let spec = c.agent_load("a b&c/é!").await.expect("ok");
    assert_eq!(spec, Some(json!({ "spec_id": "a b", "extra": 1 })));
    assert_eq!(last(&s).1, "/api/agent?id=a%20b%26c%2F%C3%A9!");
    assert_eq!(c.agent_trace("run_1").await.expect("ok"), None);
    assert_eq!(last(&s).1, "/api/agent/trace?id=run_1");
    assert_eq!(c.agent_traces("x y").await.expect("ok").len(), 0);
    assert_eq!(last(&s).1, "/api/agent/traces?spec=x%20y");
    assert_eq!(c.agent_history("x?").await.expect("ok").len(), 0);
    assert_eq!(last(&s).1, "/api/agent/history?id=x%3F");
    // The fake data is no report, so the decode fails; the request line is what matters.
    c.past_report(".omp/r.md").await.expect_err("no report");
    assert_eq!(last(&s).1, "/api/goal/reports?rel=.omp%2Fr.md");
}

#[tokio::test]
async fn lists_default_to_empty_without_data() {
    let s = fixed(Reply::Json(200, json!({ "ok": false, "error": "no" }))).await;
    let c = client(&s);
    assert_eq!(c.agent_list().await.expect("ok").len(), 0);
    assert_eq!(c.agent_templates().await.expect("ok").len(), 0);
    assert_eq!(c.agent_mcp_tools().await.expect("ok").tools.len(), 0);
    assert_eq!(c.commands().await.expect("ok").len(), 0);
    assert_eq!(c.user_commands().await.expect("ok").len(), 0);
    assert_eq!(c.remote_agent_remove("r1").await.expect("ok"), None);
    assert_eq!(
        last(&s),
        sent("POST", "/api/agents/remove", json!({ "id": "r1" }))
    );
}

#[tokio::test]
async fn a_refusal_with_data_is_returned_as_data() {
    let s = fixed(Reply::Json(
        200,
        json!({ "ok": false, "error": "bad", "data": { "errors": ["bad"] } }),
    ))
    .await;
    let reply = client(&s)
        .agent_save(&json!({ "name": "x" }))
        .await
        .expect("ok")
        .expect("data");
    assert_eq!(reply.errors, Some(vec!["bad".to_owned()]));
    assert_eq!(reply.saved, None);
    assert_eq!(
        last(&s),
        sent("POST", "/api/agent", json!({ "spec": { "name": "x" } }))
    );
}

#[tokio::test]
async fn agent_run_and_approve() {
    let s = fixed(ok(&json!({
        "output": "", "error": "", "blocked": false, "reason": "", "runId": "segrun_1",
        "paused": { "runId": "segrun_1", "nodeId": "n", "label": "ok?", "outputSoFar": "so far" }
    })))
    .await;
    let c = client(&s);
    let r = c
        .agent_run(&json!({}), "task", "")
        .await
        .expect("ok")
        .expect("data");
    assert_eq!(r.paused.expect("paused").output_so_far, "so far");
    assert_eq!(
        last(&s).2,
        json!({ "spec": {}, "prompt": "task", "model": "" })
    );
    c.agent_run_approve("segrun_1", Approval::Deny)
        .await
        .expect("ok");
    assert_eq!(
        last(&s),
        sent(
            "POST",
            "/api/agent/run/approve",
            json!({ "runId": "segrun_1", "approve": false })
        )
    );
}

#[tokio::test]
async fn switches_send_a_bool() {
    let s = fixed(ok(&Value::Null)).await;
    let c = client(&s);
    c.remote_agent_toggle("r1", Switch::On).await.expect("ok");
    assert_eq!(
        last(&s),
        sent(
            "POST",
            "/api/agents/toggle",
            json!({ "id": "r1", "enabled": true })
        )
    );
    c.automation_enable("a1", Switch::Off).await.expect("ok");
    assert_eq!(
        last(&s),
        sent(
            "POST",
            "/api/automations/enable",
            json!({ "id": "a1", "enabled": false })
        )
    );
}

#[tokio::test]
async fn optional_request_fields_are_omitted() {
    let s = fixed(ok(&Value::Null)).await;
    let c = client(&s);

    c.remote_agent_upsert(&RemoteAgentEntry::new("h", "hermes"))
        .await
        .expect("ok");
    assert_eq!(last(&s).2, json!({ "name": "h", "command": "hermes" }));

    let mut turn = EvalReportTurn::new("r", "m");
    turn.cost_usd = 0.5;
    turn.tools = vec![EvalTool::new("bash")];
    c.eval_report(&turn).await.expect("ok");
    assert_eq!(
        last(&s).2,
        json!({ "runId": "r", "model": "m", "ctxTokens": 0, "outputTokens": 0, "totalTokens": 0,
                "costUsd": 0.5, "tools": [{ "name": "bash" }] })
    );

    let mut spec = AutomationSpec::new("g", Cadence::Interval { every_min: 5 });
    spec.agent_spec_id = Some("agent_1".to_owned());
    c.automation_create(&spec).await.expect("ok");
    assert_eq!(
        last(&s).2,
        json!({ "goal": "g", "cadence": { "kind": "interval", "everyMin": 5 }, "agentSpecId": "agent_1" })
    );

    c.set_judgment(JudgmentMode::Typesafe).await.expect("ok");
    assert_eq!(last(&s).2, json!({ "mode": "typesafe" }));

    c.user_command_create(&UserCommand::new("pr", "d", "b", "send", 7.0))
        .await
        .expect("ok");
    assert_eq!(
        last(&s).2,
        json!({ "command": { "name": "pr", "description": "d", "body": "b", "mode": "send",
                             "spec_version": 1, "created_at": 7.0, "updated_at": 7.0 } })
    );
}

#[tokio::test]
async fn automations_decode_unknown_cadences() {
    let row = |cadence: Value| {
        json!({ "id": "a", "goal": "g", "condition": "c", "maxIters": 6, "cadence": cadence,
                "enabled": false, "createdAt": 1, "new": true })
    };
    let s = fixed(ok(&json!([
        row(json!({ "kind": "daily", "hhmm": "09:00" })),
        row(json!({ "kind": "weekly", "day": 1 })),
    ])))
    .await;
    let list = client(&s).automations().await.expect("ok").expect("list");
    assert_eq!(
        list[0].cadence,
        Cadence::Daily {
            hhmm: "09:00".to_owned()
        }
    );
    assert_eq!(list[1].cadence, Cadence::Unknown);
}

#[tokio::test]
async fn goal_and_automation_streams() {
    let s = fixed(Reply::Stream(vec![
        Step::Line(json!({ "type": "token", "text": "working" })),
        Step::Line(json!({ "type": "done" })),
    ]))
    .await;
    let c = client(&s);
    let stop = CancellationToken::new();
    let mut opts = GoalOpts::new("g", "c", 3);
    let mut dial = GoalDial::default();
    dial.web_fetch = Some(RiskTier::T2);
    opts.dial = Some(dial);
    let mut events = Vec::new();
    c.run_goal(&opts, |e| events.push(e), &stop)
        .await
        .expect("ok");
    assert_eq!(
        events,
        vec![
            ChatEvent::Token("working".to_owned()),
            ChatEvent::done(None)
        ]
    );
    assert_eq!(
        last(&s),
        sent(
            "POST",
            "/api/goal",
            json!({ "goal": "g", "condition": "c", "maxIters": 3, "dial": { "web-fetch": "T2" } })
        )
    );
    events.clear();
    c.automation_run("a1", |e| events.push(e), &stop)
        .await
        .expect("ok");
    assert_eq!(events.len(), 2);
    assert_eq!(
        last(&s),
        sent("POST", "/api/automations/run", json!({ "id": "a1" }))
    );
}
