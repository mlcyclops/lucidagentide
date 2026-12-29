// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Timeline dock (CHAT-151 to CHAT-160, CHAT-245 to CHAT-254) driven through real clicks and
//! keys against a fake engine, plus snapshot evidence in both themes, wide and narrow.

use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use egui::accesskit::Role;
use egui::{Key, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::chat::ChatArea;
use lucid_ui::areas::chat::timeline::{TOGGLE_TIP, TimelineDock};
use lucid_ui::areas::chat::timeline_model::Clock;
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, Method, Requests,
};
use lucid_ui::shell::MIN_SIZE;
use lucid_ui_kit::audit::audit_harness;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
/// 2026-12-21 15:00 in UTC-5, the golden's "now".
const NOW: i64 = 1_797_883_200_000;

/// Answers `/api/timeline` with `list` and `/api/timeline/session` with `session`; a `None`
/// holds that reply until the test releases it. `Err` bodies answer with an engine error.
#[derive(Clone, Default)]
struct FakeEngine {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    list: Arc<Mutex<Option<Result<String, ()>>>>,
    session: Arc<Mutex<Option<Result<String, ()>>>>,
    held: Arc<Mutex<Vec<EngineReply>>>,
}

impl fmt::Debug for FakeEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FakeEngine").finish_non_exhaustive()
    }
}

impl FakeEngine {
    fn new(list: Option<Result<String, ()>>, session: Option<Result<String, ()>>) -> Self {
        Self {
            list: Arc::new(Mutex::new(list)),
            session: Arc::new(Mutex::new(session)),
            ..Self::default()
        }
    }

    fn calls(&self) -> Vec<(Method, String, Option<String>)> {
        self.calls
            .lock()
            .expect("calls")
            .iter()
            .map(|c| (c.method, c.path.clone(), c.body.clone()))
            .collect()
    }

    fn release(&self, body: &str) {
        for r in std::mem::take(&mut *self.held.lock().expect("held")) {
            r(Ok(body.to_owned()));
        }
    }
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        // The composer's attachment policy and voice settings fetches are not what these tests count.
        if call.path == "/api/attachments/policy" || call.path == "/api/voice-settings" {
            reply(Err(EngineError::NotStarted));
            return;
        }
        let slot = if call.path.starts_with("/api/timeline/session") {
            &self.session
        } else {
            &self.list
        };
        self.calls.lock().expect("calls").push(call);
        match slot.lock().expect("slot").clone() {
            Some(Ok(b)) => reply(Ok(b)),
            Some(Err(())) => reply(Err(EngineError::NotStarted)),
            None => self.held.lock().expect("held").push(reply),
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

fn entry(id: &str, kind: &str, title: &str, ws: &str, ts: i64, extra: &str) -> String {
    format!(
        r#"{{"sessionId":"{id}","kind":"{kind}","title":"{title}","cwd":"/home/u/{ws}","wsName":"{ws}","model":"claude-opus","turns":2,"updatedAt":{ts}{extra}}}"#
    )
}

fn list(entries: &[String], total: usize, self_test: usize) -> String {
    format!(
        r#"{{"ok":true,"data":{{"entries":[{}],"total":{total},"selfTest":{self_test}}}}}"#,
        entries.join(",")
    )
}

fn sample(now: i64) -> String {
    list(
        &[
            entry("s1", "chat", "Hello timeline", "lucid", now - 60_000, ""),
            entry(
                "s2",
                "lane",
                "Fix the flaky test",
                "lucid",
                now - 3_600_000,
                r#","laneId":"l-7","laneName":"Alpha","laneEvents":3"#,
            ),
            entry("s3", "ingest", "kg ingest", "", now - 90_000_000, ""),
        ],
        3,
        0,
    )
}

const TRANSCRIPT: &str = r#"{"ok":true,"data":{"messages":[{"role":"user","text":"Why is CI red?"},{"role":"assistant","text":"The lint step failed on an unused import."}],"total":5,"userTotal":2}}"#;

fn wall_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).expect("ms"))
}

/// The chat area alone with the shell's request queue.
struct Direct {
    area: ChatArea,
    requests: Requests,
    engine: FakeEngine,
}

fn chat(engine: &FakeEngine, size: Vec2) -> Harness<'static, Direct> {
    let state = Direct {
        area: ChatArea::default(),
        requests: Requests::default(),
        engine: engine.clone(),
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut Direct| {
            let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
            s.area.composer_ui(ui, &ctx);
            s.area.ui(ui, &ctx);
        },
        state,
    );
    h.run();
    h
}

fn open(engine: &FakeEngine, size: Vec2) -> Harness<'static, Direct> {
    let mut h = chat(engine, size);
    h.get_by_role_and_label(Role::Button, TOGGLE_TIP).click();
    h.run();
    h
}

#[test]
fn toggle_opens_reads_and_closes() {
    let engine = FakeEngine::new(Some(Ok(sample(wall_now()))), None);
    let mut h = open(&engine, WIDE);
    assert_eq!(
        engine.calls(),
        [(
            Method::Get,
            "/api/timeline?limit=100&offset=0".to_owned(),
            None
        )]
    );
    for l in [
        "3 sessions",
        "Today",
        "chat",
        "lane",
        "Alpha",
        "lucid",
        "2t",
        "claude-opus",
    ] {
        assert!(h.query_all_by_label(l).next().is_some(), "{l} shown");
    }
    assert!(h.query_by_label("Hello timeline").is_some(), "title");
    h.get_by_role_and_label(Role::Button, TOGGLE_TIP).click();
    h.run();
    assert!(h.query_by_label("3 sessions").is_none(), "closed again");
}

#[test]
fn day_headers_group_and_count() {
    // A fixed afternoon: near midnight "one hour ago" is yesterday.
    let engine = FakeEngine::new(Some(Ok(sample(NOW))), None);
    let mut h = chat(&engine, WIDE);
    h.state_mut().area.set_timeline_clock(Clock {
        now_ms: NOW,
        offset_min: -300,
    });
    h.get_by_role_and_label(Role::Button, TOGGLE_TIP).click();
    h.run();
    assert!(h.query_by_label("Yesterday").is_some(), "yesterday header");
    // Today carries two rows.
    assert!(h.query_by_label("2").is_some(), "today's count");
}

#[test]
fn refresh_rescans() {
    let engine = FakeEngine::new(Some(Ok(sample(wall_now()))), None);
    let mut h = open(&engine, WIDE);
    h.get_by_label("Refresh").click();
    h.run();
    assert_eq!(engine.calls().len(), 2, "re-read");
}

#[test]
fn filter_narrows_and_esc_clears_then_closes() {
    let engine = FakeEngine::new(Some(Ok(sample(wall_now()))), None);
    let mut h = open(&engine, WIDE);
    h.get_by_role(Role::TextInput).focus();
    h.run();
    h.get_by_role(Role::TextInput).type_text("ALPHA");
    h.run();
    assert!(h.query_by_label("1 of 3 loaded match.").is_some(), "count");
    assert!(h.query_by_label("Hello timeline").is_none(), "filtered out");
    h.get_by_role(Role::TextInput).type_text("zz");
    h.run();
    assert!(
        h.query_by_label("Nothing matches \"alphazz\".").is_some(),
        "no match"
    );
    h.key_press(Key::Escape);
    h.run();
    assert!(
        h.query_by_label("Hello timeline").is_some(),
        "filter cleared"
    );
    assert!(h.query_by_label("3 sessions").is_some(), "still open");
    h.key_press(Key::Escape);
    h.run();
    assert!(h.query_by_label("3 sessions").is_none(), "closed");
    assert!(
        h.get_by_role_and_label(Role::Button, TOGGLE_TIP)
            .is_focused(),
        "focus back on the toggle"
    );
}

#[test]
fn self_test_chip_flips_and_marks_rows() {
    let engine = FakeEngine::new(Some(Ok(list(&[], 0, 4))), None);
    let mut h = open(&engine, WIDE);
    assert!(
        h.query_by_label(
            "Nothing here but self-test throwaways. 4 are hidden - use the header chip to show them."
        )
        .is_some(),
        "throwaway-only state"
    );
    *engine.list.lock().expect("list") = Some(Ok(list(
        &[entry(
            "j1",
            "chat",
            "echo demo",
            "lucid",
            wall_now(),
            r#","selfTest":true"#,
        )],
        1,
        4,
    )));
    h.get_by_label("4 self-test hidden").click();
    h.run();
    assert_eq!(
        engine.calls()[1].1,
        "/api/timeline?limit=100&offset=0&selfTest=1"
    );
    assert!(
        h.query_by_label("4 self-test shown").is_some(),
        "chip flips"
    );
    assert!(h.query_by_label("self-test").is_some(), "row badge");
}

#[test]
fn row_opens_transcript_and_second_click_clears() {
    let engine = FakeEngine::new(Some(Ok(sample(wall_now()))), None);
    let mut h = open(&engine, WIDE);
    assert!(
        h.query_by_label("Pick a session on the left to read it here.")
            .is_some(),
        "prompt"
    );
    h.get_by_label("Read the transcript of Fix the flaky test")
        .click();
    h.run();
    let (m, p, b) = engine.calls().pop().expect("session call");
    assert_eq!((m, p.as_str()), (Method::Post, "/api/timeline/session"));
    assert_eq!(b.as_deref(), Some(r#"{"id":"s2","limit":40}"#));
    assert!(
        h.query_by_label("Reading the transcript\u{2026}").is_some(),
        "loading"
    );
    for l in [
        "Lane Alpha (3 spawns)",
        "/home/u/lucid",
        "claude-opus \u{b7} 2 turns",
    ] {
        assert!(h.query_by_label(l).is_some(), "{l} in the head");
    }
    engine.release(TRANSCRIPT);
    h.run();
    for l in [
        "Showing the last 2 of 5 messages.",
        "YOU",
        "AGENT",
        "Why is CI red?",
    ] {
        assert!(h.query_by_label(l).is_some(), "{l} shown");
    }
    h.get_by_label("Read the transcript of Fix the flaky test")
        .click();
    h.run();
    assert!(
        h.query_by_label("Pick a session on the left to read it here.")
            .is_some(),
        "deselected"
    );
}

#[test]
fn honest_states() {
    let engine = FakeEngine::new(None, Some(Err(())));
    let mut h = open(&engine, WIDE);
    assert!(
        h.query_by_label("Reading the session history on this machine\u{2026}")
            .is_some(),
        "loading"
    );
    engine.release("not json");
    h.run();
    assert!(
        h.query_by_label("Timeline unavailable - the engine did not answer.")
            .is_some(),
        "unavailable"
    );
    *engine.list.lock().expect("list") = Some(Ok(list(&[], 0, 0)));
    h.get_by_label("Refresh").click();
    h.run();
    assert!(
        h.query_by_label(
            "No sessions recorded yet - chats and fleet lanes will appear here as they run."
        )
        .is_some(),
        "empty"
    );
    *engine.list.lock().expect("list") = Some(Ok(sample(wall_now())));
    h.get_by_label("Refresh").click();
    h.run();
    h.get_by_label("Read the transcript of kg ingest").click();
    h.run();
    assert!(
        h.query_by_label("Could not read this transcript.")
            .is_some(),
        "unreadable"
    );
    assert!(h.query_by_label("no folder recorded").is_none(), "cwd set");
}

#[test]
fn paging_note() {
    let now = wall_now();
    let engine = FakeEngine::new(
        Some(Ok(list(&[entry("a", "chat", "t", "w", now, "")], 250, 0))),
        None,
    );
    let h = open(&engine, WIDE);
    assert!(h.query_by_label("Showing the newest 1 of 250.").is_some());
}

#[test]
fn arrows_walk_rows_and_enter_space_open() {
    let engine = FakeEngine::new(
        Some(Ok(sample(wall_now()))),
        Some(Ok(TRANSCRIPT.to_owned())),
    );
    let mut h = open(&engine, WIDE);
    h.get_by_label("Read the transcript of Hello timeline")
        .focus();
    h.run();
    h.key_press(Key::ArrowDown);
    h.run();
    assert!(
        h.get_by_label("Read the transcript of Fix the flaky test")
            .is_focused(),
        "down"
    );
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(
        engine.calls().pop().and_then(|c| c.2).as_deref(),
        Some(r#"{"id":"s2","limit":40}"#)
    );
    h.key_press(Key::ArrowUp);
    h.run();
    h.key_press(Key::Space);
    h.run();
    assert_eq!(
        engine.calls().pop().and_then(|c| c.2).as_deref(),
        Some(r#"{"id":"s1","limit":40}"#)
    );
    h.key_press(Key::Escape);
    h.run();
    assert!(
        h.query_by_label("3 sessions").is_none(),
        "Esc from a row closes"
    );
}

#[test]
fn two_pane_when_wide_stacked_when_narrow() {
    let engine = FakeEngine::new(Some(Ok(sample(wall_now()))), None);
    let pick = "Pick a session on the left to read it here.";
    let row = "Read the transcript of Hello timeline";
    let h = open(&engine, WIDE);
    let (r, p) = (h.get_by_label(row).rect(), h.get_by_label(pick).rect());
    assert!(
        p.min.x > r.min.x + 200.0 && p.min.y < r.max.y,
        "side by side: {r:?} {p:?}"
    );
    let h = open(&engine, Vec2::new(600.0, 800.0));
    let (r, p) = (h.get_by_label(row).rect(), h.get_by_label(pick).rect());
    assert!(p.min.y > r.max.y, "detail below: {r:?} {p:?}");
}

/// The dock alone with a pinned clock, so the evidence is the same every run.
struct Dock {
    timeline: TimelineDock,
    requests: Requests,
    engine: FakeEngine,
    boot: bool,
}

fn evidence(name: &str, theme: &str, size: Vec2) {
    let palette = lucid_ui_kit::theme::palette(theme).expect("theme");
    let mut dock = TimelineDock::default();
    dock.set_clock(Clock {
        now_ms: NOW,
        offset_min: -300,
    });
    let state = Dock {
        timeline: dock,
        requests: Requests::default(),
        engine: FakeEngine::new(Some(Ok(sample(NOW))), Some(Ok(TRANSCRIPT.to_owned()))),
        boot: true,
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        move |ui, s: &mut Dock| {
            lucid_ui_kit::theme::apply(ui.ctx(), palette);
            let ctx = AreaCtx::new(palette, &s.requests, &s.engine);
            if s.boot {
                s.boot = false;
                s.timeline.toggle(egui::Id::NULL, &ctx);
            }
            s.timeline.ui(ui.ctx(), &ctx);
        },
        state,
    );
    h.run();
    h.get_by_label("Read the transcript of Fix the flaky test")
        .click();
    h.run();
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
}

#[test]
fn timeline_lucid_dark_wide() {
    evidence("CHAT-152-after-lucid-dark-wide", "lucid-dark", WIDE);
}

#[test]
fn timeline_lucid_dark_narrow() {
    evidence("CHAT-152-after-lucid-dark-narrow", "lucid-dark", NARROW);
}

#[test]
fn timeline_lucid_light_wide() {
    evidence("CHAT-152-after-lucid-light-wide", "lucid-light", WIDE);
}

#[test]
fn timeline_lucid_light_narrow() {
    evidence("CHAT-152-after-lucid-light-narrow", "lucid-light", NARROW);
}
