// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! SEC-01: the Security panel of the inspector (`securityHtml`, app.ts) driven through the whole
//! shell, so a click lands on what the user would hit. Stills: `SECURITY-266-after-*`.

mod lockdown_off;
#[path = "settings_support.rs"]
mod support;

mod double_press;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use egui::Vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::{
    Engine, EngineCall, EngineError, EngineReply, EngineStream, Method, StreamCall,
};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;
use serde_json::{Value, json};
use support::FakeEngine;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
const EVIDENCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");

/// Presses the section header `title`, scrolling it into view first.
fn open(h: &mut Harness<'static, Shell>, title: &str) {
    h.get_by_label(title).scroll_to_me();
    h.run();
    h.get_by_label(title).click();
    h.run();
    h.run();
}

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
        // A toast's fade and the frame's polls take a few frames to settle.
        .with_max_steps(64)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    h.run();
    // The inspector starts as the narrow rail; the Security button opens its panel.
    h.get_by_label("Security").click();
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
        "1 reviewed \u{b7} still isolated \u{b7} audit kept",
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
    open(&mut h, "Findings overview (3)");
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
    let body = json!({ "ok": true, "data": { "live": { "quarantined": [{}], "approved": [], "dismissed": [] } } });
    let (h, _) = harness("lucid-dark", WIDE, serving(&body));
    h.get_by_label("1+ quarantined");
    h.get_by_label("? awaiting review");
    h.get_by_label("? findings");
    h.get_by_label_contains("Provenance data is unavailable");
    h.get_by_label("Live blocks (1)");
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
    for (title, cell) in [
        ("Memory-promotion gate", "2 blocked / 5 ok"),
        ("Export audit", "sanitized"),
        ("Active runs", "host"),
    ] {
        open(&mut h, title);
        h.get_by_label(cell);
    }
}

/// The state and window of the Electron picture `SECURITY-269-before.png`.
#[test]
fn still_empty_queues_at_the_electron_size() {
    let body = json!({ "ok": true, "data": {
        "live": { "quarantined": [], "approved": [], "dismissed": [] }, "quarantine": [], "approvals": [], "findings": [],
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
    let mut body = reply();
    let state = json!({ "isolated": false, "platform": "linux" });
    body["data"]["sandbox"] = posture(&state)["data"]["sandbox"].clone();
    let (mut h, _) = harness(theme, size, serving(&body));
    h.remove_cursor();
    h.run();
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    // The inspector is the right panel: nothing of it may spill left of its edge or off window.
    let edge = h.get_by_label("Security tab").rect().left() - 12.0;
    for label in [
        "2 quarantined",
        "5 promoted facts",
        "Quarantine review (2)",
        "1 reviewed \u{b7} still isolated \u{b7} audit kept",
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

/// Two live blocks over an unisolated sandbox: the state of `SECURITY-LIVE-BLOCKS-before.png`.
fn still_live(theme: &str, size: Vec2, tag: &str) {
    let name = format!("SECURITY-127-after-{theme}-{tag}");
    let mut body = two_blocks();
    // The Linux host of the Electron picture: the posture row and no switch.
    let state = json!({ "isolated": false, "platform": "linux" });
    body["data"]["sandbox"] = posture(&state)["data"]["sandbox"].clone();
    let (mut h, _) = harness(theme, size, serving(&body));
    h.remove_cursor();
    h.run();
    if tag == "narrow" {
        // The blocks lie under the fold of the smallest window.
        h.get_by_label("Dismiss all 2").scroll_to_me();
        h.run();
    }
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(EVIDENCE));
}

#[test]
fn still_live_dark_wide() {
    still_live("lucid-dark", WIDE, "wide");
}

#[test]
fn still_live_dark_narrow() {
    still_live("lucid-dark", NARROW, "narrow");
}

#[test]
fn still_live_light_wide() {
    still_live("lucid-light", WIDE, "wide");
}

#[test]
fn still_live_light_narrow() {
    still_live("lucid-light", NARROW, "narrow");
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

fn block(id: &str, tool: &str) -> Value {
    json!({ "id": id, "tool": tool, "severity": "high", "findings": "3",
            "reason": "quarantined: hidden characters", "at": "2099-01-01T00:00:00Z",
            "status": "quarantined" })
}

fn live(active: &[Value], approved: &[Value], dismissed: &[Value]) -> Value {
    json!({ "ok": true, "data": {
        "live": { "quarantined": active, "approved": approved, "dismissed": dismissed },
        "quarantine": [], "approvals": [], "findings": [], "promotion": [], "exports": [], "runs": [],
    }})
}

fn two_blocks() -> Value {
    live(&[block("b1", "bash"), block("b2", "fetch")], &[], &[])
}

fn press(h: &mut Harness<'static, Shell>, label: &str) {
    h.get_all_by_label(label).next().expect(label).click();
    // A few frames, not `run`: a timed toast would fade before it is read.
    h.run_steps(4);
}

fn shown(h: &Harness<'static, Shell>, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

fn body_of(engine: &FakeEngine, path: &str) -> Vec<Value> {
    engine
        .calls_to(path)
        .iter()
        .map(|c| serde_json::from_str(c.body.as_deref().unwrap_or("null")).unwrap_or_default())
        .collect()
}

#[test]
fn dismiss_posts_the_block_and_says_it_stays_blocked() {
    let mut done = block("b1", "bash");
    done["status"] = json!("dismissed");
    let engine = serving(&two_blocks()).post(
        "/api/security/dismiss",
        &json!({ "ok": true, "data": done }).to_string(),
    );
    let (mut h, engine) = harness("lucid-dark", WIDE, engine);
    let reads = engine.calls_to("/api/security").len();
    press(&mut h, "Dismiss");
    assert_eq!(
        body_of(&engine, "/api/security/dismiss"),
        [json!({ "id": "b1" })]
    );
    assert!(engine.calls_to("/api/security").len() > reads, "reloaded");
    assert!(shown(&h, "Dismissed \u{b7} still blocked"));
}

#[test]
fn a_dismiss_the_engine_refuses_or_never_answers_claims_nothing() {
    let refused = serving(&two_blocks()).fail(Method::Post, "/api/security/dismiss", "boom");
    let (mut h, _) = harness("lucid-dark", WIDE, refused);
    press(&mut h, "Dismiss");
    assert!(shown(&h, "Could not dismiss"));
    assert!(!shown(&h, "Dismissed \u{b7} still blocked") && !shown(&h, "Already handled"));

    let silent = serving(&two_blocks()).silent(Method::Post, "/api/security/dismiss");
    let (mut h, engine) = harness("lucid-dark", WIDE, silent);
    press(&mut h, "Dismiss");
    press(&mut h, "Dismiss");
    assert_eq!(
        engine.calls_to("/api/security/dismiss").len(),
        1,
        "held off"
    );
    assert!(!shown(&h, "Dismissed \u{b7} still blocked") && !shown(&h, "Could not dismiss"));
}

#[test]
fn dismiss_all_takes_two_presses() {
    let engine = serving(&two_blocks()).post(
        "/api/security/dismiss-all",
        r#"{"ok":true,"data":{"dismissed":2}}"#,
    );
    let (mut h, engine) = harness("lucid-dark", WIDE, engine);
    press(&mut h, "Dismiss all 2");
    assert!(
        engine.calls_to("/api/security/dismiss-all").is_empty(),
        "armed only"
    );
    press(&mut h, "Confirm: dismiss 2?");
    assert_eq!(engine.calls_to("/api/security/dismiss-all").len(), 1);
    assert!(shown(&h, "2 dismissed \u{b7} still blocked"));
}

#[test]
fn approve_needs_the_engine_to_say_approved() {
    let engine = serving(&two_blocks()).post(
        "/api/security/approve",
        &json!({ "ok": true, "data": block("b1", "bash") }).to_string(),
    );
    let (mut h, engine) = harness("lucid-dark", WIDE, engine);
    press(&mut h, "Approve & retry");
    assert_eq!(
        body_of(&engine, "/api/security/approve"),
        [json!({ "id": "b1" })]
    );
    assert!(
        shown(&h, "Could not release the block"),
        "still quarantined"
    );
    assert!(!shown(&h, "Released \u{b7} audited"));

    let mut done = block("b1", "bash");
    done["status"] = json!("approved");
    let engine = serving(&two_blocks()).post(
        "/api/security/approve",
        &json!({ "ok": true, "data": done }).to_string(),
    );
    let (mut h, _) = harness("lucid-dark", WIDE, engine);
    press(&mut h, "Approve & retry");
    assert!(shown(&h, "Released \u{b7} audited"));
}

/// An engine whose live blocks change while the panel is open.
#[derive(Debug, Clone)]
struct Feed(Rc<RefCell<(Value, Vec<EngineCall>)>>);

impl Engine for Feed {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let body = (call.path == "/api/security").then(|| self.0.borrow().0.to_string());
        self.0.borrow_mut().1.push(call);
        if let Some(body) = body {
            reply(Ok(body));
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

impl Feed {
    fn count(&self, path: &str) -> usize {
        self.0.borrow().1.iter().filter(|c| c.path == path).count()
    }
}

/// The panel with two blocks, some frames before its next read, which brings a new one if `fresh`; and where the
/// first block's Approve is.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag, named where it is passed"
)]
fn before_a_read(fresh: bool) -> (Harness<'static, Shell>, Feed, egui::Pos2) {
    let open = || {
        let feed = Feed(Rc::new(RefCell::new((two_blocks(), Vec::new()))));
        let mut h = Harness::builder()
            .with_size(WIDE)
            .with_step_dt(0.03)
            .build_ui_state(
                |ui, shell: &mut Shell| shell.ui(ui),
                Shell::new(Box::new(feed.clone())),
            );
        h.run_steps(20);
        h.get_by_label("Security").click();
        h.run_steps(20);
        (h, feed)
    };
    let (mut h, feed) = open();
    let reads = feed.count("/api/security");
    let frames = (1..2000).find(|_| {
        h.step();
        feed.count("/api/security") > reads
    });
    let (mut h, feed) = open();
    h.run_steps(frames.expect("the panel reads again") - 3);
    if fresh {
        feed.0.borrow_mut().0 = live(
            &[
                block("new", "fetch"),
                block("b1", "bash"),
                block("b2", "fetch"),
            ],
            &[],
            &[],
        );
    }
    let first = h.get_all_by_label("Approve & retry").next();
    let at = first.expect("a block").rect().center();
    (h, feed, at)
}

#[expect(clippy::fn_params_excessive_bools, reason = "a press or a release")]
fn button(h: &mut Harness<'static, Shell>, pos: egui::Pos2, down: bool) {
    h.event(egui::Event::PointerMoved(pos));
    h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: down,
        modifiers: egui::Modifiers::NONE,
    });
}

#[test]
fn a_press_never_releases_the_block_that_came_under_it() {
    // A press at the place of the first button, held for `held` frames; which blocks were released by then.
    let press = |h: &mut Harness<'static, Shell>, feed: &Feed, at, held| {
        button(h, at, true);
        h.run_steps(held);
        button(h, at, false);
        h.run_steps(4);
        let calls = &feed.0.borrow().1;
        let sent = calls.iter().filter(|c| c.path == "/api/security/approve");
        let ids: Vec<Value> = sent
            .map(|c| serde_json::from_str(c.body.as_deref().unwrap_or("null")).unwrap_or_default())
            .collect();
        json!(ids)
    };
    let b1 = json!([{ "id": "b1" }]);

    let (mut h, feed, at) = before_a_read(false);
    assert_eq!(press(&mut h, &feed, at, 6), b1, "a usual press");

    let (mut h, feed, at) = before_a_read(true);
    let sent = press(&mut h, &feed, at, 6);
    assert_eq!(h.query_all_by_label("Approve & retry").count(), 3);
    assert_eq!(sent, b1, "a block came while the button was down");

    let (mut h, feed, at) = before_a_read(true);
    h.run_steps(6);
    assert_eq!(h.query_all_by_label("Approve & retry").count(), 3);
    assert_eq!(
        press(&mut h, &feed, at, 1),
        json!([]),
        "a block that just came"
    );
    h.run_steps(20);
    let new = json!([{ "id": "new" }]);
    assert_eq!(press(&mut h, &feed, at, 1), new, "once it was seen");
}

/// Ends every turn at once and keeps the answer to Approve until the test gives it.
#[derive(Clone, Default)]
struct Turns(Rc<RefCell<(Vec<String>, Vec<EngineReply>)>>);

impl std::fmt::Debug for Turns {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Turns")
    }
}

impl Engine for Turns {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        match call.path.as_str() {
            "/api/security" => reply(Ok(two_blocks().to_string())),
            "/api/security/approve" => self.0.borrow_mut().1.push(reply),
            _ => reply(Err(EngineError::Failed("refused".into()))),
        }
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        let (stream, sink) = EngineStream::new();
        if let StreamCall::Send(p) = call {
            self.0.borrow_mut().0.push(p.text);
            sink.push(lucid_api::ChatEvent::from_value(
                json!({ "type": "done", "text": "ok" }),
            ));
        }
        sink.finish(Ok(()));
        stream
    }
}

/// The prompts sent when Approve is answered late; with `second`, another prompt ran before the answer.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag, named where it is passed"
)]
fn sent_around_a_late_release(second: bool) -> Vec<String> {
    let engine = Turns::default();
    let mut h = Harness::builder()
        .with_size(WIDE)
        .with_step_dt(0.03)
        .build_ui_state(
            |ui, shell: &mut Shell| shell.ui(ui),
            Shell::new(Box::new(engine.clone())),
        );
    h.run_steps(20);
    let say = |h: &mut Harness<'static, Shell>, text: &str| {
        let field = egui::accesskit::Role::MultilineTextInput;
        h.get_by_role(field).focus();
        h.run_steps(3);
        h.get_by_role(field).type_text(text);
        h.run_steps(3);
        h.key_press(egui::Key::Enter);
        h.run_steps(8);
    };
    say(&mut h, "first");
    h.get_by_label("Security").click();
    h.run_steps(40);
    press(&mut h, "Approve & retry");
    if second {
        say(&mut h, "second");
    }
    let reply = engine.0.borrow_mut().1.remove(0);
    let mut done = block("b1", "bash");
    done["status"] = json!("approved");
    reply(Ok(json!({ "ok": true, "data": done }).to_string()));
    h.run_steps(10);
    assert!(shown(&h, "Released \u{b7} audited"), "the release landed");
    engine.0.borrow().0.clone()
}

#[test]
fn a_late_release_sends_the_stopped_prompt_only_when_no_other_ran_since() {
    assert_eq!(sent_around_a_late_release(false), ["first", "first"]);
    assert_eq!(
        sent_around_a_late_release(true),
        ["first", "second"],
        "the newer prompt is not sent again"
    );
}

#[test]
fn released_and_dismissed_blocks_stay_listed() {
    let body = live(&[], &[block("a", "bash")], &[block("d", "fetch")]);
    let (mut h, _) = harness("lucid-dark", WIDE, serving(&body));
    h.get_by_label("No active blocks - everything released, dismissed, or clean.");
    h.get_by_label("1 released this session \u{b7} audited");
    assert!(!shown(&h, "Approve & retry"), "folded");
    open(&mut h, "1 dismissed \u{b7} still blocked \u{b7} audited");
    h.get_by_label("Approve & retry");
    assert!(!shown(&h, "Dismiss"));
}

#[test]
fn a_lone_surrogate_in_a_reason_does_not_blank_the_panel() {
    let body = two_blocks()
        .to_string()
        .replace("hidden characters", "cut \\ud800");
    let engine = FakeEngine::default().get("/api/security", &body);
    // No font draws the replacement character; the app shows a box for it, the harness panics.
    #[expect(clippy::arc_with_non_send_sync, reason = "single-threaded test handle")]
    let shared = Shared(Arc::new(engine));

    let mut shell = Shell::new(Box::new(shared));
    shell.set_theme("lucid-dark");
    let mut h = Harness::builder()
        .with_size(WIDE)
        .allow_missing_glyphs()
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    h.get_by_label("Security").click();
    h.run();
    h.get_by_label("2 quarantined");
}

#[test]
fn the_rail_badge_counts_and_names_what_waits() {
    let (h, _) = harness("lucid-dark", WIDE, serving(&two_blocks()));
    h.get_by_label("2 items awaiting review");
}

fn posture(state: &Value) -> Value {
    let mut body = live(&[], &[], &[]);
    body["data"]["sandbox"] = json!({ "state": state, "egressBlocks": [], "grants": [] });
    body
}

#[test]
fn every_posture_shows_its_pill_and_opens_when_not_isolated() {
    let state = |isolated: bool, blocked: Option<&str>| {
        json!({ "backend": "bwrap", "isolated": isolated, "execBlocked": blocked,
                "proxied": true, "platform": "linux" })
    };
    for (s, pill) in [
        (state(false, None), "not isolated"),
        (state(false, Some("probe failed")), "exec blocked"),
    ] {
        let (h, _) = harness("lucid-dark", WIDE, serving(&posture(&s)));
        h.get_by_label(pill);
    }
    let (mut h, _) = harness("lucid-dark", WIDE, serving(&posture(&state(true, None))));
    assert!(!shown(&h, "isolated"), "folded while isolated");
    open(&mut h, "Runtime sandbox");
    h.get_by_label("isolated");

    let mut off = posture(&state(false, None));
    off["data"]["sandbox"]["control"] = json!({ "available": true, "userOff": true });
    let (h, _) = harness("lucid-dark", WIDE, serving(&off));
    h.get_by_label("off");
}

fn switchable() -> Value {
    let mut body = posture(&json!({ "isolated": false, "platform": "win32" }));
    body["data"]["sandbox"]["control"] =
        json!({ "available": true, "userOff": false, "policyLocked": false });
    body["data"]["sandbox"]["grants"] =
        json!([{ "path": "C:\\data", "mode": "rx", "grantedAt": "2026-11-02", "reason": "x" }]);
    body
}

#[test]
fn switch_add_and_revoke_post_and_toast_the_engines_reason() {
    let engine = serving(&switchable())
        .post(
            "/api/security/sandbox/mode",
            r#"{"ok":true,"data":{"changed":false,"detail":"policy says no"}}"#,
        )
        .post(
            "/api/security/sandbox-grant/add",
            r#"{"ok":true,"data":{"added":true,"detail":"Added C:\\new"}}"#,
        )
        .post(
            "/api/security/sandbox-grant/revoke",
            r#"{"ok":true,"data":{"revoked":false,"detail":"access denied"}}"#,
        );
    let (mut h, engine) = harness("lucid-dark", Vec2::new(1320.0, 1200.0), engine);
    press(&mut h, "Turn off");
    assert_eq!(
        body_of(&engine, "/api/security/sandbox/mode"),
        [json!({ "mode": "off" })]
    );
    assert!(shown(&h, "Sandbox unchanged"));
    press(&mut h, "Add folder (read-write)");
    assert_eq!(
        body_of(&engine, "/api/security/sandbox-grant/add"),
        [json!({ "mode": "rw" })]
    );
    assert!(shown(&h, "Folder added"));
    press(&mut h, "Revoke");
    assert_eq!(
        body_of(&engine, "/api/security/sandbox-grant/revoke"),
        [json!({ "path": "C:\\data" })]
    );
    assert!(shown(&h, "Revoke failed"));
}

/// The blocks close up when one is dismissed.
#[test]
fn a_second_press_dismisses_no_second_block() {
    let mut done = block("b1", "bash");
    done["status"] = json!("dismissed");
    let engine = serving(&two_blocks()).post(
        "/api/security/dismiss",
        &json!({ "ok": true, "data": done }).to_string(),
    );
    let (mut h, engine) = harness("lucid-dark", WIDE, engine);
    // Buttons that were just scrolled take no press for a moment: scroll first, then wait.
    let first = h.query_all_by_label("Dismiss").next().expect("a block");
    first.scroll_to_me();
    h.run_steps(8);
    double_press::one_each(&mut h, "Dismiss", |_| {
        body_of(&engine, "/api/security/dismiss").len()
    });
}
