// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `app` route family against the in-process fake engine. The cases port the `bridge.ts` wire behavior of
//! `getData`, `post` and the fail-open reads.

#[allow(
    dead_code,
    clippy::allow_attributes,
    reason = "each test file uses a subset of the shared fake engine"
)]
mod support;

use lucid_api::Client;
use lucid_api::app::{
    BuildFlavor, CodeActivityRead, JobOutcome, MissedPolicy, Switch, SystemLevel, SystemRead,
    TriviaReseed,
};
use serde_json::{Map, Value, json};
use support::{Reply, Server};

const TOKEN: &str = "t0k3n";

fn client(s: &Server) -> Client {
    Client::new(s.port, TOKEN).expect("client")
}

fn job_json(id: &str) -> Value {
    json!({
        "id": id, "name": "nightly", "prompt": "run the suite", "cron": "0 3 * * *",
        "armed": true, "autoApprove": false, "maxMinutes": 30, "missed": "run-once",
        "createdAt": 1, "lastRunAt": null, "lastOutcome": "ok", "suspended": null,
        "nextFireAt": null, "history": [{ "startedAt": 2, "endedAt": 3, "outcome": "from-the-future" }],
        "target": { "name": "lane", "cwd": "/w", "repo": "x/y" }, "osTask": null
    })
}

#[tokio::test]
async fn jobs_list_decodes_the_wire_shape_and_keeps_null_next_fire() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": {
            "jobs": [job_json("j1")], "running": ["j1"],
            "upcoming": [{ "at": 9, "jobId": "j1", "name": "nightly", "lane": "lane", "repo": "y" }],
            "uiAttached": true,
            "externalWake": { "userOn": false, "on": false, "managed": null, "platform": "linux" }
        } }))
    })
    .await;
    let data = client(&s)
        .jobs_list()
        .await
        .expect("answered")
        .expect("jobs");
    let job = &data.jobs[0];
    assert_eq!(job.missed, MissedPolicy::RunOnce);
    assert_eq!(job.last_outcome, Some(JobOutcome::Ok));
    assert_eq!(job.next_fire_at, None);
    assert_eq!(job.history[0].outcome, JobOutcome::Unknown);
    assert!(!job.once);
    assert_eq!(data.running, ["j1"]);
    assert_eq!(data.upcoming[0].job_id, "j1");
    assert_eq!(
        data.external_wake.expect("wake").platform.as_deref(),
        Some("linux")
    );
}

#[tokio::test]
async fn jobs_list_is_none_when_the_envelope_has_no_data() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": false, "error": "locked" }))).await;
    assert_eq!(client(&s).jobs_list().await.expect("answered"), None);
}

#[tokio::test]
async fn jobs_update_sends_id_and_patch_in_one_body() {
    let s =
        Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": job_json("j1") }))).await;
    let mut patch = Map::new();
    patch.insert("armed".into(), json!(false));
    let job = client(&s).jobs_update("j1", &patch).await.expect("job");
    assert_eq!(job.id, "j1");
    assert_eq!(
        s.bodies("/api/jobs/update"),
        [json!({ "id": "j1", "patch": { "armed": false } })]
    );
}

#[tokio::test]
async fn a_refused_job_write_reads_as_none_not_an_error() {
    let s =
        Server::start(|_| Reply::Json(400, json!({ "ok": false, "error": "no such job" }))).await;
    let c = client(&s);
    assert_eq!(c.jobs_delete("gone").await, None);
    assert_eq!(c.jobs_run("gone").await, None);
    assert_eq!(c.jobs_update("gone", &Map::new()).await, None);
}

#[tokio::test]
async fn jobs_create_sends_the_spec_as_is() {
    let s =
        Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": job_json("new") }))).await;
    let spec = json!({ "name": "n", "cron": "* * * * *", "extra": [1] });
    assert_eq!(client(&s).jobs_create(&spec).await.expect("job").id, "new");
    assert_eq!(s.bodies("/api/jobs"), [spec]);
}

#[tokio::test]
async fn delete_run_and_external_wake_post_their_bodies() {
    let s = Server::start(|r| match r.path.as_str() {
        "/api/jobs/delete" => Reply::Json(200, json!({ "ok": true, "data": { "deleted": true } })),
        "/api/jobs/run" => Reply::Json(200, json!({ "ok": true, "data": { "started": true } })),
        _ => Reply::Json(
            200,
            json!({ "ok": true, "data": { "userOn": true, "on": true, "managed": "on" } }),
        ),
    })
    .await;
    let c = client(&s);
    assert!(c.jobs_delete("j1").await.expect("delete").deleted);
    assert!(c.jobs_run("j1").await.expect("run").started);
    let wake = c.jobs_external_wake(Switch::On).await.expect("wake");
    assert!(wake.on);
    assert_eq!(s.bodies("/api/jobs/delete"), [json!({ "id": "j1" })]);
    assert_eq!(s.bodies("/api/jobs/run"), [json!({ "id": "j1" })]);
    assert_eq!(
        s.bodies("/api/jobs/external-wake"),
        [json!({ "enabled": true })]
    );
}

#[tokio::test]
async fn jobs_targets_decodes_live_and_remembered_lanes() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "targets": [
            { "laneId": "a", "name": "A", "cwd": "/a", "live": true, "model": "m", "repo": "r" },
            { "laneId": "b", "name": "B", "cwd": "/b", "live": false }
        ] } }),
        )
    })
    .await;
    let t = client(&s).jobs_targets().await.expect("targets");
    assert!(t.targets[0].live);
    assert_eq!(t.targets[1].model, None);
}

#[tokio::test]
async fn explain_refusal_comes_back_as_ok_false_with_the_engine_error() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": false, "data": { "ok": false, "error": "CUI lockdown" }, "error": "CUI lockdown" }))
    })
    .await;
    let r = client(&s).explain_command("rm -rf /").await.expect("reply");
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("CUI lockdown"));
    assert_eq!(s.bodies("/api/explain"), [json!({ "command": "rm -rf /" })]);
}

#[tokio::test]
async fn trivia_reseed_sends_the_opts_and_decodes_questions() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": {
            "ok": true, "count": 1, "usedSources": ["kg"], "model": "m",
            "questions": [{ "topic": "t", "q": "q?", "c": ["a", "b", "c", "d"], "a": 2, "x": "because" }]
        } }))
    })
    .await;
    let opts: TriviaReseed = serde_json::from_value(json!({
        "model": "m",
        "role": "developer",
        "sources": { "sessions": false, "kg": true, "codegraph": false }
    }))
    .expect("opts");
    let seed = client(&s).trivia_reseed(&opts).await.expect("seed");
    assert_eq!(seed.questions[0].a, 2);
    assert_eq!(seed.blocked, None);
    assert_eq!(
        s.bodies("/api/trivia/reseed"),
        [
            json!({ "model": "m", "role": "developer", "sources": { "sessions": false, "kg": true, "codegraph": false } })
        ]
    );
}

#[tokio::test]
async fn code_activity_asks_for_a_recount_only_when_asked() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": {
            "workspaces": [], "totals": { "added": 1, "deleted": 0, "files": 1 },
            "month": "2026-12", "daysInMonth": 31, "countedAt": null
        } }),
        )
    })
    .await;
    let c = client(&s);
    assert_eq!(
        c.code_activity(CodeActivityRead::Cached)
            .await
            .expect("cached")
            .days_in_month,
        31
    );
    c.code_activity(CodeActivityRead::Recount)
        .await
        .expect("counted");
    assert_eq!(s.count("/api/code-activity"), 1);
    assert_eq!(s.count("/api/code-activity?count=1"), 1);
}

#[tokio::test]
async fn ui_prefs_drop_non_string_values_and_read_none_without_a_prefs_object() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "prefs": { "theme": "dark", "n": 3 } } }),
        )
    })
    .await;
    let prefs = client(&s).ui_prefs().await.expect("prefs");
    assert_eq!(prefs.len(), 1);
    assert_eq!(prefs["theme"], "dark");

    let s =
        Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": { "prefs": [] } }))).await;
    assert_eq!(client(&s).ui_prefs().await, None);
}

#[tokio::test]
async fn set_ui_pref_posts_null_to_clear_and_refused_keys_read_none() {
    let s = Server::start(|r| match r.body.get("value") {
        Some(Value::Null) => Reply::Json(200, json!({ "ok": true, "data": { "prefs": {} } })),
        _ => Reply::Json(
            400,
            json!({ "ok": false, "error": "unknown preference or malformed value" }),
        ),
    })
    .await;
    let c = client(&s);
    assert_eq!(
        c.set_ui_pref("theme", None).await.expect("cleared").len(),
        0
    );
    assert_eq!(c.set_ui_pref("bogus", Some("x")).await, None);
    assert_eq!(
        s.bodies("/api/ui/prefs")[0],
        json!({ "key": "theme", "value": null })
    );
}

#[tokio::test]
async fn guides_and_arcade_games_map_ids_to_paths() {
    let s = Server::start(|r| match r.path.as_str() {
        "/api/guides" => Reply::Json(
            200,
            json!({ "ok": true, "data": { "advisor": "/g/advisor.md" } }),
        ),
        _ => Reply::Json(
            200,
            json!({ "ok": true, "data": { "snake": "/games/snake.html" } }),
        ),
    })
    .await;
    let c = client(&s);
    assert_eq!(
        c.guides().await.expect("guides")["advisor"],
        "/g/advisor.md"
    );
    assert_eq!(
        c.arcade_games().await.expect("games")["snake"],
        "/games/snake.html"
    );
}

#[tokio::test]
async fn intel_news_decodes_items_with_unknown_age() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": {
            "items": [{ "title": "A headline here", "source": "Defense One", "host": "defenseone.com", "ageMin": null }, { "title": "B", "source": "S", "host": "h", "ageMin": 12 }],
            "fetchedAt": 5, "stale": false
        } }))
    })
    .await;
    let news = client(&s).intel_news().await.expect("news");
    assert_eq!(news.items[0].age_min, None);
    assert_eq!(news.items[1].age_min, Some(12.0));
    assert!(!news.stale);
}

#[tokio::test]
async fn system_status_asks_fresh_only_when_asked_and_reads_malformed_as_none() {
    let ok = json!({
        "snap": { "cpuModel": "x", "cores": 4, "speedMHz": 2500, "cpuBusyPct": null, "memTotalMB": 8192, "memFreeMB": 2048 },
        "verdict": { "level": "strained", "weakCpu": false, "reasons": ["memory"] },
        "procs": [{ "name": "node", "count": 2, "memMB": 512, "cpuSec": null }]
    });
    let s =
        Server::start(move |_| Reply::Json(200, json!({ "ok": true, "data": ok.clone() }))).await;
    let c = client(&s);
    let st = c.system_status(SystemRead::Cached).await.expect("status");
    assert_eq!(st.verdict.level, SystemLevel::Strained);
    assert_eq!(st.procs[0].mem_mb, 512.0);
    c.system_status(SystemRead::Fresh).await.expect("fresh");
    assert_eq!(s.count("/api/system"), 1);
    assert_eq!(s.count("/api/system?fresh=1"), 1);

    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "snap": {}, "verdict": { "level": "panic" } } }),
        )
    })
    .await;
    assert_eq!(client(&s).system_status(SystemRead::Cached).await, None);
}

#[tokio::test]
async fn build_info_is_none_without_creator_build_or_features() {
    let good = json!({
        "flavor": "creator", "creatorBuild": true, "appId": "lucid", "productName": "LUCID",
        "displayName": "LUCID", "version": "1.0.0", "defaultPort": 7000, "port": 7001,
        "authProtocol": "token", "dataRoot": "/d", "settingsFile": "/s", "personalDir": "/p",
        "vaultScope": "user", "platform": "linux", "portRolledFrom": null, "capabilities": ["creator"],
        "features": { "creatorMode": true, "integrationRegistry": true, "localMonitoring": false,
            "cpuGpuOdometer": true, "creatorLibrary": true }
    });
    let s =
        Server::start(move |_| Reply::Json(200, json!({ "ok": true, "data": good.clone() }))).await;
    let info = client(&s).build_info().await.expect("info");
    assert_eq!(info.flavor, BuildFlavor::Creator);
    assert!(info.features.creator_library);
    assert_eq!(info.capabilities, ["creator"]);

    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "flavor": "agent", "creatorBuild": "no" } }),
        )
    })
    .await;
    assert_eq!(client(&s).build_info().await, None);
}

#[tokio::test]
async fn an_odd_stored_job_number_neither_hides_the_list_nor_looks_empty() {
    let s = Server::start(|_| {
        let mut job = job_json("j1");
        job["maxMinutes"] = json!(22.5);
        job["createdAt"] = json!(1.5);
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "jobs": [job], "running": [], "upcoming": [] } }),
        )
    })
    .await;
    let c = client(&s);
    let data = c.jobs_list().await.expect("answered").expect("jobs");
    assert!(data.jobs[0].max_minutes > 22.0);
    let s = Server::start(|_| Reply::Close).await;
    assert!(client(&s).jobs_list().await.is_err());
}
