// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Memory panel of the inspector (`memoryHtml`, app.ts) driven through the whole shell over a
//! fake engine. Stills: `APPA-508-after-*`.

mod lockdown_off;
#[path = "settings_support.rs"]
mod support;

use std::sync::Arc;

use egui::Vec2;
use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::{Engine, EngineCall, EngineReply, Method};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;
use serde_json::{Value, json};
use support::FakeEngine;

/// High enough to hold every section open.
const TALL: Vec2 = Vec2::new(1320.0, 2600.0);
const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
const EVIDENCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
const FRAME: f32 = 1.0 / 60.0;
const PROBE: &str = "Live API-key probe";

/// The shell owns its engine; the test keeps a handle to read the calls.
#[derive(Debug)]
struct Shared(Arc<FakeEngine>);

impl Engine for Shared {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        self.0.call(call, reply);
    }

    fn is_running(&self) -> bool {
        true
    }
}

/// The shell with its Memory tab open, `dt` seconds between frames.
// `FakeEngine` records calls in a `RefCell`; the tests are single-threaded.
#[expect(clippy::arc_with_non_send_sync, reason = "single-threaded test handle")]
fn harness_at(
    theme: &str,
    size: Vec2,
    engine: FakeEngine,
    dt: f32,
) -> (Harness<'static, Shell>, Arc<FakeEngine>) {
    let engine = Arc::new(engine);
    let mut shell = Shell::new(Box::new(Shared(Arc::clone(&engine))));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(dt)
        .with_max_steps(64)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run_steps(4);
    h.get_by_role_and_label(Role::Button, "Memory & context")
        .click();
    h.run_steps(4);
    (h, engine)
}

fn harness(engine: FakeEngine) -> (Harness<'static, Shell>, Arc<FakeEngine>) {
    harness_at("lucid-dark", TALL, engine, FRAME)
}

fn ok(data: &Value) -> String {
    json!({ "ok": true, "data": data }).to_string()
}

fn budget(label: &str, used: f64) -> Value {
    json!({ "label": label, "used": used, "status": "ok", "resetsAt": null })
}

fn memory() -> Value {
    json!({
        "session": {
            "path": "/s.jsonl", "model": "claude-opus-5-6", "turns": 4, "window": 200_000,
            "current": 40_000, "peak": 150_000, "prompts": [10_000, 20_000, 150_000, 40_000],
            "cache": { "read": 90_000, "write": 5_000, "fresh": 4_000, "hit": 0.91 },
            "cost": 1.25, "started": "2026-01-01T00:00:00Z",
        },
        "compaction": { "strategy": "summarize", "threshold": "80%" },
        "budgets": [budget("Claude 5 Hour", 0.25), budget("OpenAI Weekly", 0.5)],
        "harness": {
            "layers": [{ "layer": "archive", "rows": "42", "detail": "sanitized turns" }],
            "facts": [{ "entity": "repo", "statement": "uses bun", "trust_label": "trusted" }],
            "gate": { "promoted": 3, "blocked": 2 },
        },
        "aiLoc": {
            "totals": { "added": 1500, "removed": 300, "edits": 12, "models": 2, "repos": 1 },
            "byModel": [
                { "model": "anthropic/claude-opus-5-6", "added": 1200, "removed": 250, "edits": 9 },
                { "model": "gpt-6", "added": 301, "removed": 50, "edits": 3 },
            ],
            "rows": [{ "model": "gpt-6", "repo": "/work/lucid", "identity": "DESK-1",
                       "identitySource": "workstation", "edits": 3, "added": 302, "removed": 51 }],
            "identities": ["DESK-1"],
        },
    })
}

fn ledger() -> Value {
    let model = |id: &str, cost: f64, savings: f64| {
        json!({ "model": id, "turns": 30, "tokens": { "total": 800_000 }, "cost": { "total": cost },
                "savings": savings, "cacheHitRate": 0.6 })
    };
    json!({
        "models": [model("claude-opus-5-6", 10.0, 33.0), model("gpt-6", 2.0, 4.5), model("o9", 0.5, 0.0)],
        "totals": { "sessions": 7, "turns": 90, "tokens": 2_500_000, "cost": 12.5, "savings": 37.5,
                    "cacheHitRate": 0.83 },
        "bySource": { "local": { "cost": 0, "tokens": 0 } },
        "files": 7, "truncated": false,
    })
}

fn no_ledger() -> Value {
    json!({ "models": [], "totals": {}, "bySource": {}, "files": 0, "truncated": false })
}

fn serving(memory: &Value, ledger: &Value) -> FakeEngine {
    let config = json!([{ "id": "model", "currentValue": "anthropic/claude-opus-5-6", "options": [
        { "value": "anthropic/claude-opus-5-6", "name": "Claude Opus 5.6" },
    ]}]);
    let activity =
        json!({ "month": "June 2026", "totals": { "added": 5200, "deleted": 700, "files": 31 } });
    FakeEngine::default()
        .get("/api/config", &ok(&config))
        .get("/api/memory", &ok(memory))
        .get("/api/usage", &ok(ledger))
        .get("/api/code-activity", &ok(&activity))
        .get(
            "/api/ratelimits",
            &ok(&json!({ "enabled": false, "limits": [] })),
        )
}

fn shown(h: &Harness<'static, Shell>, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

#[track_caller]
fn all_shown(h: &Harness<'static, Shell>, labels: &[&str]) {
    for label in labels {
        assert!(shown(h, label), "not shown: {label}");
    }
}

fn press(h: &mut Harness<'static, Shell>, label: &str) {
    h.get_by_label(label).click();
    // A few frames, not `run`: a timed toast would fade before it is read.
    h.run_steps(6);
}

fn probe_is_on(h: &Harness<'static, Shell>) -> bool {
    let probe = h.get_by_role_and_label(Role::CheckBox, PROBE);
    probe.accesskit_node().toggled() == Some(Toggled::True)
}

#[test]
fn the_ledger_and_the_open_sections_show_the_replys_figures() {
    let (mut h, _) = harness(serving(&memory(), &ledger()));
    all_shown(
        &h,
        &[
            "$12.50",
            "$37.50",
            "75% off full price",
            "83%",
            "workspace activity \u{b7} June 2026",
            "+5.2k",
            "-700",
            "31 files",
            "2.50M tokens \u{b7} 90 turns \u{b7} 3 models \u{b7} 7 sessions \u{b7} all provider/subscription",
            "$10.00",
            // Open by default.
            "40.0k / 200.0k",
            "150.0k / 200.0k",
            "75%",
            "Sparkline over 4 turns, at most 150.0k",
            "prompt tokens per turn",
            "cached 90.0k",
            "cache-build 5.0k",
            "full-price 4.0k",
            "spend $1.25",
            "91%",
        ],
    );
    assert!(!shown(&h, "$2.00"), "the other models are folded away");
    press(&mut h, "Cost & savings ledger (2)");
    all_shown(&h, &["gpt-6", "$2.00", "$4.50", "$0.50", "-"]);
}

#[test]
fn the_folded_sections_open_with_their_rows() {
    let (mut h, _) = harness(serving(&memory(), &ledger()));
    for (title, cells) in [
        (
            "AI-authored code (2)",
            &[
                "added +1.5k",
                "removed \u{2212}300",
                "attributed to DESK-1",
                "Claude Opus 5.6",
                "+1.2k",
                "lucid",
                "DESK-1 \u{2302}",
                "+302",
                "\u{2212}51",
            ][..],
        ),
        ("Compaction policy", &["strategy", "summarize", "80%"]),
        (
            "Provider budget (2)",
            &[
                "current model",
                "Cached used: 25% \u{b7} Estimated remaining: about 75%",
                "Cached used: 50% \u{b7} Estimated remaining: about 50%",
            ],
        ),
        (
            "Memory layers",
            &[
                "archive",
                "42",
                "promoted 3",
                "blocked 2",
                "uses bun",
                "trusted",
            ],
        ),
    ] {
        assert!(!shown(&h, cells[0]), "{title} starts folded");
        press(&mut h, title);
        all_shown(&h, cells);
    }
    assert_eq!(
        h.query_all_by_label("current model").count(),
        1,
        "only Claude serves the current model"
    );
    h.get_by_label_contains("Subscription plan: unknown. Reports are cached");
}

#[test]
fn a_cut_off_ledger_and_local_spend_say_so() {
    let mut cut_off = ledger();
    cut_off["files"] = json!(400);
    cut_off["truncated"] = json!(true);
    cut_off["bySource"]["local"]["cost"] = json!(2.0);
    let (h, _) = harness(serving(&memory(), &cut_off));
    all_shown(&h, &["showing the 400 most recent sessions"]);
    h.get_by_label_contains("7 sessions \u{b7} local $2.00");
    assert!(
        h.query_by_label_contains("all provider/subscription")
            .is_none()
    );
}

#[test]
fn without_a_session_the_empty_texts_show() {
    const NO_SESSION: &str = "No omp session yet - launch omp and send a message.";
    const NO_TRANSCRIPT: &str = "No omp session transcript yet - launch omp and send a message.";
    let (h, _) = harness(serving(&Value::Null, &no_ledger()));
    all_shown(&h, &[NO_SESSION]);

    let empty = json!({ "session": null, "compaction": null, "budgets": null, "harness": null, "aiLoc": null });
    let (mut h, _) = harness(serving(&empty, &no_ledger()));
    all_shown(
        &h,
        &[
            NO_TRANSCRIPT,
            "No harness memory yet - the memory layers fill in once the security gate records activity in a session.",
        ],
    );
    for absent in ["Context window", "Compaction policy", "Provider budget"] {
        assert!(!shown(&h, absent), "{absent}");
    }
    press(&mut h, "AI-authored code");
    h.get_by_label_contains("No AI-authored lines recorded yet");

    // The ledger spans every session, so it stays and stands in for the empty text.
    let (h, _) = harness(serving(&Value::Null, &ledger()));
    all_shown(&h, &["$12.50"]);
    assert!(!shown(&h, NO_SESSION));
}

#[test]
fn a_refused_or_unreadable_reply_says_so_and_claims_no_figures() {
    let good = || serving(&memory(), &ledger());
    let refused = json!({ "ok": false, "error": "not now" }).to_string();
    for engine in [
        good()
            .fail(Method::Get, "/api/memory", "boom")
            .fail(Method::Get, "/api/usage", "boom"),
        good()
            .get("/api/memory", &refused)
            .get("/api/usage", &refused),
        good()
            .get("/api/memory", "<html>")
            .get("/api/usage", "<html>"),
        serving(&json!("text"), &json!({ "models": "none" })),
    ] {
        let (h, _) = harness(engine);
        all_shown(&h, &["Memory state is unknown.", "Cost ledger is unknown."]);
        for claim in ["$0.00", "$12.50", "0 / 0", "AI-authored code"] {
            assert!(!shown(&h, claim), "{claim}");
        }
        assert!(h.query_by_label_contains("No omp session").is_none());
    }
}

#[test]
fn figures_missing_from_the_reply_are_unknown_not_zero() {
    let mut holes = memory();
    holes["session"] = json!({ "model": "m", "prompts": [], "cache": {} });
    let (h, _) = harness(serving(&holes, &json!({ "models": [{ "model": "m" }] })));
    all_shown(&h, &["? / ?", "cached ?", "spend ?", "no turns yet"]);
    for claim in ["$0.00", "0 / 0", "cached 0"] {
        assert!(!shown(&h, claim), "{claim}");
    }
}

#[test]
fn refresh_reads_the_reports_and_the_limits_again() {
    let engine = serving(&memory(), &ledger())
        .get("/api/budget", &ok(&json!([budget("Claude 5 Hour", 0.75)])))
        .get(
            "/api/ratelimits?force=1",
            &ok(&json!({ "enabled": false, "limits": [] })),
        );
    let (mut h, engine) = harness(engine);
    press(&mut h, "Provider budget (2)");
    assert_eq!(engine.calls_to("/api/ratelimits").len(), 1);
    assert_eq!(engine.calls_to("/api/budget").len(), 0);
    press(&mut h, "Refresh");
    assert_eq!(engine.calls_to("/api/budget").len(), 1);
    assert_eq!(engine.calls_to("/api/ratelimits?force=1").len(), 1);
    all_shown(
        &h,
        &[
            "Usage cache re-read",
            "Cached used: 75% \u{b7} Estimated remaining: about 25%",
        ],
    );
}

#[test]
fn a_failed_refresh_keeps_the_reports_and_the_probe_reads_unknown() {
    // Neither `/api/budget` nor the forced probe has a route: both fail.
    let (mut h, _) = harness(serving(&memory(), &ledger()));
    press(&mut h, "Provider budget (2)");
    assert!(!probe_is_on(&h), "off by default");
    press(&mut h, "Refresh");
    all_shown(
        &h,
        &[
            "Usage unavailable",
            "Cached used: 25% \u{b7} Estimated remaining: about 75%",
            "The state of the live API-key probe is unknown.",
        ],
    );
    assert!(!shown(&h, "Usage cache re-read"));
    assert!(!shown(&h, PROBE), "no switch in a state nobody knows");
}

#[test]
fn the_probe_turns_on_when_the_engine_confirms_it() {
    let limit = json!({ "provider": "anthropic", "label": "Anthropic API", "used": 0.4,
                        "remaining": 1500, "limit": 2500, "resetsAt": null });
    let engine = serving(&memory(), &ledger())
        .get("/api/budget", &ok(&memory()["budgets"]))
        .post(
            "/api/ratelimits",
            &ok(&json!({ "rateLimitProbe": true, "keys": {} })),
        )
        .get(
            "/api/ratelimits?force=1",
            &ok(&json!({ "enabled": true, "limits": [limit] })),
        );
    let (mut h, engine) = harness(engine);
    press(&mut h, "Provider budget (2)");
    press(&mut h, PROBE);
    let posts: Vec<_> = engine
        .calls_to("/api/ratelimits")
        .into_iter()
        .filter(|c| c.method == Method::Post)
        .filter_map(|c| c.body)
        .collect();
    assert_eq!(posts, [r#"{"enabled":true}"#]);
    assert_eq!(engine.calls_to("/api/ratelimits?force=1").len(), 1);
    assert!(probe_is_on(&h));
    // The re-read that follows the switch puts its own toast on top of "Live probe on", as in Electron.
    all_shown(
        &h,
        &[
            "Usage cache re-read",
            "API key \u{b7} live",
            "Anthropic API",
            "40%",
            "1.5k left \u{b7} resets -",
        ],
    );
}

#[test]
fn a_probe_switch_the_engine_did_not_make_shows_the_engines_state() {
    let good = || serving(&memory(), &ledger());
    for engine in [
        good().fail(Method::Post, "/api/ratelimits", "boom"),
        good().post("/api/ratelimits", r#"{"ok":false,"error":"locked"}"#),
        good().post("/api/ratelimits", &ok(&json!({ "rateLimitProbe": false }))),
    ] {
        let (mut h, engine) = harness(engine);
        press(&mut h, "Provider budget (2)");
        press(&mut h, PROBE);
        all_shown(&h, &["Could not change the live probe"]);
        assert!(!shown(&h, "Live probe on"));
        assert!(!probe_is_on(&h), "the engine says it is off");
        assert_eq!(engine.calls_to("/api/ratelimits?force=1").len(), 0);
    }
}

#[test]
fn the_ledger_is_read_on_the_beat_and_only_while_the_tab_shows() {
    // Half a second a frame: longer, and a press is no click any more.
    let (mut h, engine) = harness_at("lucid-dark", TALL, serving(&memory(), &ledger()), 0.5);
    let reads = |path: &str| engine.calls_to(path).len();
    let before = (reads("/api/usage"), reads("/api/memory"));
    h.run_steps(24);
    let usage = reads("/api/usage") - before.0;
    let snapshot = reads("/api/memory") - before.1;
    assert!((2..=4).contains(&usage), "every four seconds: {usage}");
    assert_eq!(usage, snapshot, "on the frame's own beat");
    assert_eq!(reads("/api/ratelimits"), 0, "the budget section is folded");

    h.get_by_label("Security tab").click();
    h.run_steps(4);
    let hidden = (reads("/api/usage"), reads("/api/code-activity"));
    h.run_steps(24);
    assert_eq!(
        (reads("/api/usage"), reads("/api/code-activity")),
        hidden,
        "nothing while hidden"
    );
}

#[test]
fn one_model_over_two_routes_is_two_different_rows() {
    let option = |id: &str, name: &str| json!({ "value": id, "name": name });
    let config = json!([{ "id": "model", "currentValue": "anthropic/claude-opus-5-6", "options": [
        option("anthropic/claude-opus-5-6", "Claude Opus 5.6"),
        option("openai/gpt-6", "GPT-6"),
        option("openai-codex/gpt-6", "GPT-6"),
    ]}]);
    let mut routes = ledger();
    routes["models"][1]["model"] = json!("openai/gpt-6");
    routes["models"][2]["model"] = json!("openai-codex/gpt-6");
    let engine = serving(&memory(), &routes).get("/api/config", &ok(&config));
    let (mut h, _) = harness(engine);
    press(&mut h, "Cost & savings ledger (2)");
    all_shown(&h, &["openai/gpt-6", "openai-codex/gpt-6"]);
    assert!(!shown(&h, "GPT-6"), "the list has one name for both");
}

#[test]
fn a_snapshot_on_its_way_lands_after_a_refresh() {
    let engine = serving(&memory(), &ledger())
        .get("/api/budget", &ok(&json!([budget("Claude 5 Hour", 0.75)])))
        .holding(Method::Get, "/api/memory");
    let (mut h, engine) = harness(engine);
    engine.release();
    h.run_steps(2);
    press(&mut h, "Provider budget (2)");
    // Until the next beat asks for the snapshot again.
    for _ in 0..400 {
        if engine.waiting() > 0 {
            break;
        }
        h.run_steps(1);
    }
    assert_eq!(engine.waiting(), 1, "the next snapshot is out");

    press(&mut h, "Refresh");
    let refreshed = "Cached used: 75% \u{b7} Estimated remaining: about 25%";
    all_shown(&h, &[refreshed]);
    assert_eq!(engine.waiting(), 1, "and nothing asked for another");

    engine.release();
    h.run_steps(2);
    all_shown(
        &h,
        &["Cached used: 25% \u{b7} Estimated remaining: about 75%"],
    );
    assert!(!shown(&h, refreshed), "the snapshot that landed is shown");
}

fn still(theme: &str, size: Vec2, tag: &str) {
    let name = format!("APPA-508-after-{theme}-{tag}");
    let (mut h, _) = harness_at(theme, size, serving(&memory(), &ledger()), FRAME);
    h.remove_cursor();
    h.run();
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(EVIDENCE));
}

#[test]
fn still_dark_wide() {
    still("lucid-dark", WIDE, "wide");
}

#[test]
fn still_dark_narrow() {
    still("lucid-dark", NARROW, "narrow");
}

#[test]
fn still_light_wide() {
    still("lucid-light", WIDE, "wide");
}

#[test]
fn still_light_narrow() {
    still("lucid-light", NARROW, "narrow");
}
