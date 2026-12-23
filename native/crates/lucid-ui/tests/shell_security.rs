// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! SEC-01: the Security panel of the inspector (`securityHtml`, app.ts) driven through the whole
//! shell, so a click lands on what the user would hit. Stills: `SECURITY-266-after-*`.

#[path = "settings_support.rs"]
mod support;

use std::sync::Arc;

use egui::Vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::{Engine, EngineCall, EngineReply, Method};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;
use serde_json::{Value, json};
use support::FakeEngine;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
const EVIDENCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");

/// The shell owns its engine; the test keeps a handle to read the calls.
#[derive(Debug)]
struct Shared(Arc<FakeEngine>);

impl Engine for Shared {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.0.call(call, reply);
    }

    fn is_running(&self) -> bool {
        true
    }
}

// `FakeEngine` records calls in a `RefCell`; the tests are single-threaded.
#[expect(clippy::arc_with_non_send_sync, reason = "single-threaded test handle")]
fn harness(
    theme: &str,
    size: Vec2,
    engine: FakeEngine,
) -> (Harness<'static, Shell>, Arc<FakeEngine>) {
    let engine = Arc::new(engine);
    let mut shell = Shell::new(Box::new(Shared(Arc::clone(&engine))));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    h.run();
    (h, engine)
}

fn reply() -> Value {
    let row = |id: &str, source: &str| {
        json!({ "artifact_id": id, "source": source, "trust_label": "quarantined",
                "risk_score": 9, "verdict": "quarantine" })
    };
    json!({ "ok": true, "data": {
        "live": { "quarantined": [], "approved": [], "dismissed": [], "total": 0 },
        "quarantine": [row("art_7f3a", "web"), row("art_91bc", "file"), row("art_old", "web")],
        "approvals": [row("art_appr", "mcp")],
        "findings": [{ "finding_type": "bidi_override", "severity": "high", "source": "web", "n": 3 }],
        "promotion": [{ "outcome": "blocked", "n": 2 }, { "outcome": "promoted", "n": 5 }],
        "exports": [{ "export_type": "report", "sanitization_status": "sanitized", "reviewer": "user" }],
        "runs": [],
        "acks": { "artifacts": { "art_old": { "at": "t" } }, "findingsSeen": null },
    }})
}

fn serving(body: &Value) -> FakeEngine {
    FakeEngine::default().get("/api/security", &body.to_string())
}

fn acking(body: &Value) -> FakeEngine {
    serving(body).post("/api/security/ack", r#"{"ok":true,"data":{"acked":1}}"#)
}

fn posted(engine: &FakeEngine) -> Vec<Value> {
    engine
        .calls_to("/api/security/ack")
        .iter()
        .map(|c| serde_json::from_str(c.body.as_deref().unwrap_or("null")).unwrap_or_default())
        .collect()
}

#[test]
fn counters_leave_out_reviewed_rows() {
    let (h, _) = harness("lucid-dark", WIDE, serving(&reply()));
    for label in [
        "2 quarantined",
        "1 awaiting review",
        "3 findings",
        "5 promoted facts",
        "Quarantine review (2)",
        "Approval queue (1)",
        "Findings overview (3)",
        "1 reviewed",
    ] {
        h.get_by_label(label);
    }
}

#[test]
fn reviewed_and_mark_all_post_the_ids_and_read_again() {
    let (mut h, engine) = harness("lucid-dark", WIDE, acking(&reply()));
    let reads = engine.calls_to("/api/security").len();
    h.get_all_by_label("Reviewed")
        .next()
        .expect("a row")
        .click();
    h.run();
    h.run();
    assert_eq!(posted(&engine), [json!({ "ids": ["art_7f3a"] })]);
    assert!(engine.calls_to("/api/security").len() > reads, "reloaded");
    assert!(
        h.query_all_by_label("Marked reviewed").next().is_some(),
        "toast"
    );
    h.get_by_label("Mark all 2 reviewed").click();
    h.run();
    h.run();
    assert_eq!(
        posted(&engine)[1],
        json!({ "ids": ["art_7f3a", "art_91bc"] })
    );
}

#[test]
fn empty_queues_say_so_and_count_zero() {
    let mut body = reply();
    body["data"]["quarantine"] = json!([]);
    body["data"]["approvals"] = json!([]);
    let (h, _) = harness("lucid-dark", WIDE, serving(&body));
    h.get_by_label("Quarantine review (0)");
    h.get_by_label("Approval queue (0)");
    h.get_by_label("Nothing awaiting review");
    h.get_by_label("No approvals waiting");
    assert!(h.query_by_label("Reviewed").is_none());
}

#[test]
fn findings_seen_posts_and_toasts() {
    let (mut h, engine) = harness("lucid-dark", WIDE, acking(&reply()));
    h.get_by_label("Findings overview (3)").click();
    h.run();
    h.get_by_label("Mark all seen").scroll_to_me();
    h.run();
    h.get_by_label("Mark all seen").click();
    h.run();
    h.run();
    assert_eq!(posted(&engine), [json!({ "findings": true })]);
    assert!(
        h.query_all_by_label("Findings marked seen")
            .next()
            .is_some(),
        "toast"
    );
}

#[test]
fn a_refused_ack_never_claims_success() {
    let engine = serving(&reply()).fail(Method::Post, "/api/security/ack", "boom");
    let (mut h, _) = harness("lucid-dark", WIDE, engine);
    h.get_all_by_label("Reviewed")
        .next()
        .expect("a row")
        .click();
    h.run();
    h.run();
    assert!(
        h.query_all_by_label("Could not mark reviewed")
            .next()
            .is_some(),
        "toast"
    );
    assert!(h.query_all_by_label("Marked reviewed").next().is_none());
}

#[test]
fn a_failed_or_unreadable_read_shows_no_counts() {
    for engine in [
        FakeEngine::default().fail(Method::Get, "/api/security", "gate down"),
        serving(&json!({ "ok": false })),
        FakeEngine::default().get("/api/security", "<html>"),
    ] {
        let (h, _) = harness("lucid-dark", WIDE, engine);
        h.get_by_label("Security state is unknown.");
        assert!(h.query_by_label_contains("quarantined (").is_none());
        assert!(h.query_by_label("0 quarantined").is_none());
        assert!(h.query_by_label("0 awaiting review").is_none());
    }
}

#[test]
fn missing_provenance_tables_are_unknown_not_zero() {
    let body = json!({ "ok": true, "data": { "live": { "quarantined": [{}] } } });
    let (h, _) = harness("lucid-dark", WIDE, serving(&body));
    h.get_by_label("1+ quarantined");
    h.get_by_label("? awaiting review");
    h.get_by_label("? findings");
    h.get_by_label_contains("Provenance data is unavailable");
    h.get_by_label_contains("1 live block this session");
    assert!(h.query_by_label_contains("Quarantine review").is_none());
}

#[test]
fn audit_sections_open_with_their_rows() {
    let mut body = reply();
    body["data"]["quarantine"] = json!([]);
    body["data"]["approvals"] = json!([]);
    body["data"]["runs"] =
        json!([{ "kind": "chat", "mode": "agent", "sandbox_profile": "host", "status": "active" }]);
    let (mut h, _) = harness("lucid-dark", WIDE, serving(&body));
    for (title, line) in [
        ("Memory-promotion gate", "2 blocked / 5 ok"),
        ("Export audit", "report \u{b7} sanitized \u{b7} user"),
        ("Active runs", "chat \u{b7} agent \u{b7} host \u{b7} active"),
    ] {
        h.get_by_label(title).click();
        h.run();
        h.get_by_label(line);
    }
}

/// The state and window of the Electron picture `SECURITY-269-before.png`.
#[test]
fn still_empty_queues_at_the_electron_size() {
    let body = json!({ "ok": true, "data": {
        "live": { "quarantined": [] }, "quarantine": [], "approvals": [], "findings": [],
        "promotion": [], "exports": [], "runs": [],
    }});
    let name = "SECURITY-269-after-lucid-dark-electron-size";
    let (mut h, _) = harness("lucid-dark", Vec2::new(1440.0, 900.0), serving(&body));
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(EVIDENCE));
}

fn still(theme: &str, size: Vec2, tag: &str) {
    let name = format!("SECURITY-266-after-{theme}-{tag}");
    let (mut h, _) = harness(theme, size, serving(&reply()));
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    // The inspector is the right panel: nothing of it may spill left of its edge or off window.
    let edge = h.get_by_label("Security").rect().left();
    for label in [
        "2 quarantined",
        "5 promoted facts",
        "Quarantine review (2)",
        "1 reviewed",
        "Active protection",
    ] {
        let r = h.get_by_label(label).rect();
        assert!(
            r.left() >= edge - 1.0 && r.right() <= size.x,
            "{name} {label}: {r:?}"
        );
    }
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
