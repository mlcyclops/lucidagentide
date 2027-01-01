// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Lane preview snapshots on a fleet card and the Goal panel's scheduled automations, against a
//! fake engine answering the real route shapes: snapshot evidence and a box audit in Lucid Dark
//! and Lucid Light, wide and narrow, plus the writes as the renderer's bridge sends them.

mod unlocked;

mod double_press;

use std::sync::{Arc, Mutex};

use egui::Key;
use egui::Vec2;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::fleet::shots::lane_shots::{LaneShot, record_lane_shot};
use lucid_ui::areas::{
    Area, AreaCtx, AreaId, Engine, EngineCall, EngineError, EngineReply, Method, Requests, fleet,
};
use lucid_ui_kit::audit::{AuditBox, MIN_GAP, audit_boxes, audit_harness, collect_boxes};
use lucid_ui_kit::theme::{self, Palette};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);

const POPULATED: &str = include_str!("../../../fixtures/lucid-ui/fleet/status_populated.json");
const STATUS_EMPTY: &str = include_str!("../../../fixtures/lucid-ui/fleet/status_empty.json");
const BOARDS_NONE: &str = include_str!("../../../fixtures/lucid-ui/fleet/boards_none.json");
const AUTOMATIONS: &str = include_str!("../../../fixtures/lucid-ui/fleet/shots/automations.json");
const T_EMPTY: &str = include_str!("../../../fixtures/lucid-ui/fleet/lane/transcript_empty.json");

/// A fixed wall clock (epoch ms), so the quiet chip and other ages stay put.
fn clock() -> f64 {
    1_766_300_430_000.0
}

/// One call the fake engine saw: method, path, body.
type Asked = (Method, String, Option<String>);

/// Answers each call from a fixed table, synchronously, and records what was asked.
#[derive(Debug)]
struct FakeEngine {
    /// `GET /api/fleet/status`.
    status: &'static str,
    /// `GET /api/automations`; `None` fails.
    automations: Option<&'static str>,
    /// The reply to every POST.
    post_reply: &'static str,
    asked: Arc<Mutex<Vec<Asked>>>,
}

impl Engine for FakeEngine {
    /// A lane watch that stays silent; the live turn has its own tests in `fleet_lane.rs`.
    fn stream(&self, _: lucid_ui::areas::StreamCall) -> lucid_ui::areas::EngineStream {
        lucid_ui::areas::EngineStream::new().0
    }

    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.asked
            .lock()
            .expect("lock")
            .push((call.method, call.path.clone(), call.body.clone()));
        let body = match (call.method, call.path.as_str()) {
            (Method::Get, "/api/fleet/status") => Some(self.status),
            (Method::Get, "/api/fleet/boards") => Some(BOARDS_NONE),
            (Method::Get, "/api/automations") => self.automations,
            (Method::Get, p) if p.starts_with("/api/fleet/transcript") => Some(T_EMPTY),
            (Method::Post, _) => Some(self.post_reply),
            (Method::Get, p) if unlocked::settings(p).is_some() => unlocked::settings(p),
            other => panic!("unexpected call {other:?}"),
        };
        reply(
            body.map(str::to_owned)
                .ok_or(EngineError::Failed("offline".into())),
        );
    }

    fn is_running(&self) -> bool {
        true
    }
}

struct State {
    area: Box<dyn Area>,
    engine: FakeEngine,
    requests: Requests,
    opened: Option<AreaId>,
    toasts: Vec<String>,
    palette: &'static Palette,
    applied: bool,
}

fn shot(lane: &str, n: i64, title: &str) -> LaneShot {
    LaneShot {
        lane_id: lane.into(),
        at: 1_766_300_000_000 + n * 60_000,
        data_url: format!(
            "data:image/webp;base64,UklGR{}",
            "A".repeat(4000 + 37 * usize::try_from(n).unwrap_or(0))
        ),
        title: title.into(),
        path: format!("/home/alex/projects/web/{title}"),
    }
}

/// Lanes 1 and 3 of the populated fixture took pictures; recording is idempotent across tests
/// (recorded once per test binary).
fn record_shots() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(record_all);
}

fn record_all() {
    for (n, t) in [
        (1, "index.html"),
        (2, "settings.html"),
        (3, "localhost:5173"),
    ] {
        record_lane_shot(shot("lane-1", n, t));
    }
    record_lane_shot(shot("lane-3", 9, "report.html"));
}

fn harness(
    theme_id: &str,
    size: Vec2,
    automations: Option<&'static str>,
) -> Harness<'static, State> {
    harness_on(theme_id, size, automations, POPULATED)
}

/// [`harness`] over the given fleet status.
fn harness_on(
    theme_id: &str,
    size: Vec2,
    automations: Option<&'static str>,
    status: &'static str,
) -> Harness<'static, State> {
    record_shots();
    let palette = theme::palette(theme_id).expect("theme");
    let state = State {
        area: fleet::area_at(clock),
        engine: FakeEngine {
            status,
            automations,
            post_reply: r#"{"ok":true,"data":{}}"#,
            asked: Arc::default(),
        },
        requests: Requests::default(),
        opened: None,
        toasts: Vec::new(),
        palette,
        applied: false,
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut State| {
            if !lucid_ui_kit::look::enabled(ui.ctx()) {
                lucid_ui_kit::look::enable(ui.ctx());
                ui.ctx().request_repaint();
                return;
            }
            if !s.applied {
                theme::apply(ui.ctx(), s.palette);
                s.applied = true;
            }
            let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
            egui::Frame::new()
                .fill(s.palette.color("bg-1").unwrap_or_default())
                .inner_margin(12)
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    s.area.ui(ui, &ctx);
                });
            if let Some(id) = s.requests.take_open() {
                s.opened = Some(id);
            }
            s.toasts
                .extend(s.requests.take_toasts().into_iter().map(|t| t.title));
        },
        state,
    );
    h.run();
    h
}

/// The body as a value: key order depends on which `serde_json` features the build unifies.
fn post(path: &str, body: &str) -> (String, serde_json::Value) {
    (path.to_owned(), serde_json::from_str(body).expect("json"))
}

fn posts(h: &Harness<'_, State>) -> Vec<(String, serde_json::Value)> {
    h.state()
        .engine
        .asked
        .lock()
        .expect("lock")
        .iter()
        .filter(|(m, ..)| *m == Method::Post)
        .map(|(_, p, b)| post(p, b.as_deref().unwrap_or("null")))
        .collect()
}

fn gets(h: &Harness<'_, State>, path: &str) -> usize {
    h.state()
        .engine
        .asked
        .lock()
        .expect("lock")
        .iter()
        .filter(|(m, p, _)| *m == Method::Get && p == path)
        .count()
}

fn open_panel(h: &mut Harness<'_, State>) {
    h.get_by_label("More").click();
    h.run();
    h.get_by_label("Automations").click();
    h.run();
}

fn snap(h: &mut Harness<'_, State>, name: &str) {
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
    let report = audit_harness(h);
    assert!(report.is_clean(), "{name}: {report:?}");
}

/// Only the boxes inside the modal are audited; the evidence runs with no lanes, so no grid
/// control sits under it.
fn snap_modal(h: &mut Harness<'_, State>, name: &str) {
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
    let bound = ["Goal", "Close"]
        .iter()
        .map(|l| h.get_by_label(l).rect())
        .chain(h.get_all_by_label("Delete").map(|n| n.rect()))
        .reduce(egui::Rect::union)
        .expect("modal");
    let boxes: Vec<AuditBox> = collect_boxes(h)
        .into_iter()
        .filter(|b| bound.contains_rect(b.rect))
        .map(|b| AuditBox { parent: None, ..b })
        .collect();
    let report = audit_boxes(&boxes, MIN_GAP);
    assert!(report.is_clean(), "{name}: {report:?}");
}

/// FLEET-803: the strip on the lane cards.
fn strip_evidence(theme_id: &str, tag: &str) {
    let size = if tag == "wide" { WIDE } else { NARROW };
    let mut h = harness(theme_id, size, Some(AUTOMATIONS));
    h.get_by_label("3 preview snapshots");
    snap(&mut h, &format!("FLEET-803-after-{theme_id}-{tag}"));
}

/// FLEET-613: the automations panel.
fn panel_evidence(theme_id: &str, tag: &str) {
    let size = if tag == "wide" { WIDE } else { NARROW };
    let mut h = harness_on(theme_id, size, Some(AUTOMATIONS), STATUS_EMPTY);
    open_panel(&mut h);
    h.get_by_label("Scheduled automations");
    snap_modal(&mut h, &format!("FLEET-613-after-{theme_id}-{tag}"));
}

#[test]
fn strip_lucid_dark_wide() {
    strip_evidence("lucid-dark", "wide");
}

#[test]
fn strip_lucid_dark_narrow() {
    strip_evidence("lucid-dark", "narrow");
}

#[test]
fn strip_lucid_light_wide() {
    strip_evidence("lucid-light", "wide");
}

#[test]
fn strip_lucid_light_narrow() {
    strip_evidence("lucid-light", "narrow");
}

#[test]
fn automations_lucid_dark_wide() {
    panel_evidence("lucid-dark", "wide");
}

#[test]
fn automations_lucid_dark_narrow() {
    panel_evidence("lucid-dark", "narrow");
}

#[test]
fn automations_lucid_light_wide() {
    panel_evidence("lucid-light", "wide");
}

#[test]
fn automations_lucid_light_narrow() {
    panel_evidence("lucid-light", "narrow");
}

#[test]
fn strip_is_newest_first_from_the_agent_and_opens_the_preview() {
    let mut h = harness("lucid-dark", WIDE, Some(AUTOMATIONS));
    assert_eq!(h.get_all_by_label("From the agent").count(), 2);
    h.get_by_label("1 preview snapshot");
    let names: Vec<String> = h
        .query_all_by_label_contains("Open the preview:")
        .map(|n| n.accesskit_node().label().unwrap_or_default())
        .collect();
    assert_eq!(
        names[..3],
        [
            "Open the preview: localhost:5173, from api-server",
            "Open the preview: settings.html, from api-server",
            "Open the preview: index.html, from api-server",
        ]
    );
    h.get_by_label("Open the preview: settings.html, from api-server")
        .click();
    h.run();
    assert_eq!(h.state().opened, Some(AreaId::Preview));
}

#[test]
fn automation_rows_show_cadence_kind_and_last_result() {
    let mut h = harness("lucid-dark", WIDE, Some(AUTOMATIONS));
    assert_eq!(gets(&h, "/api/automations"), 0, "read only when opened");
    open_panel(&mut h);
    assert_eq!(gets(&h, "/api/automations"), 1);
    h.get_by_label_contains("every 2h \u{b7} last: met:");
    h.get_by_label_contains("daily at 08:30 \u{b7} last: suspended:");
    h.get_by_label("every 15m \u{b7} not run yet");
    h.get_by_label("Agent run \u{b7} Run agent: crm-logger");
    assert_eq!(h.get_all_by_label("Enable").count(), 2);
    assert_eq!(h.get_all_by_label("Disable").count(), 1);
}

#[test]
fn toggle_and_delete_post_as_the_bridge_and_reload() {
    let mut h = harness("lucid-dark", WIDE, Some(AUTOMATIONS));
    open_panel(&mut h);
    h.get_by_label("Disable").click();
    h.run();
    h.get_all_by_label("Delete").next().expect("delete").click();
    h.run();
    assert_eq!(
        posts(&h),
        [
            post("/api/automations/enable", r#"{"enabled":false,"id":"a1"}"#),
            post("/api/automations/delete", r#"{"id":"a1"}"#),
        ]
    );
    assert_eq!(
        gets(&h, "/api/automations"),
        3,
        "each write reads the list again"
    );
}

#[test]
fn save_creates_disabled_automation_or_warns() {
    let mut h = harness("lucid-dark", WIDE, Some(AUTOMATIONS));
    open_panel(&mut h);
    h.get_by_label("Save automation").click();
    h.run();
    assert_eq!(posts(&h), []);
    assert_eq!(h.state().toasts, ["Add a goal"]);
    h.get_by_label("Goal").focus();
    h.run();
    h.get_by_label("Goal").type_text("Nightly dependency audit");
    h.run();
    h.get_by_label("Save automation").click();
    h.run();
    let (path, body) = posts(&h).pop().expect("post");
    assert_eq!(path, "/api/automations");
    assert_eq!(
        body,
        post(
            "/api/automations",
            r#"{"cadence":{"everyMin":60.0,"kind":"interval"},"condition":"Nightly dependency audit","goal":"Nightly dependency audit","maxIters":6}"#
        )
        .1
    );
    assert_eq!(h.state().toasts, ["Add a goal", "Automation saved"]);
    h.state_mut().engine.post_reply = r#"{"ok":false,"error":"invalid cadence"}"#;
    h.get_by_label("Save automation").click();
    h.run();
    assert_eq!(
        h.state().toasts.last().map(String::as_str),
        Some("Could not save")
    );
}

/// Holds every reply until released, like a real engine answering after a later frame.
#[derive(Default)]
struct Held(Mutex<Vec<(EngineCall, EngineReply)>>);

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Held")
    }
}

impl Engine for Held {
    /// A lane watch that stays silent; the live turn has its own tests in `fleet_lane.rs`.
    fn stream(&self, _: lucid_ui::areas::StreamCall) -> lucid_ui::areas::EngineStream {
        lucid_ui::areas::EngineStream::new().0
    }

    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.0.lock().expect("lock").push((call, reply));
    }

    fn is_running(&self) -> bool {
        true
    }
}

#[test]
fn save_reply_toasts_after_the_panel_closed() {
    let palette = theme::palette("lucid-dark").expect("theme");
    let mut area = fleet::area();
    let engine = Held::default();
    let requests = Requests::default();
    let mut h = Harness::builder().with_size(WIDE).build_ui(|ui| {
        let ctx = AreaCtx::new(palette, &requests, &engine);
        area.ui(ui, &ctx);
    });
    h.run();
    h.get_by_label("More").click();
    h.run();
    h.get_by_label("Automations").click();
    h.run();
    h.get_by_label("Goal").focus();
    h.run();
    h.get_by_label("Goal").type_text("Nightly audit");
    h.run();
    h.get_by_label("Save automation").click();
    h.run();
    // A second press before the answer: Save is off, so one schedule is made.
    h.get_by_label("Save automation").click();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    assert!(h.query_by_label("Scheduled automations").is_none());
    drop(h);
    let held = std::mem::take(&mut *engine.0.lock().expect("lock"));
    let mut posts = 0;
    for (call, reply) in held {
        let body = match call.method {
            Method::Post => {
                posts += 1;
                r#"{"ok":false,"error":"invalid cadence"}"#
            }
            _ => r#"{"ok":true,"data":[]}"#,
        };
        reply(Ok(body.to_owned()));
    }
    assert_eq!(posts, 1, "the second press sent nothing");
    let mut h = Harness::builder().with_size(WIDE).build_ui(|ui| {
        let ctx = AreaCtx::new(palette, &requests, &engine);
        area.ui(ui, &ctx);
    });
    h.run();
    // Once the answer is here, Save sends again.
    h.get_by_label("More").click();
    h.run();
    h.get_by_label("Automations").click();
    h.run();
    h.get_by_label("Save automation").click();
    h.run();
    drop(h);
    let again = engine.0.lock().expect("lock");
    let again = again.iter().filter(|(c, _)| c.method == Method::Post);
    assert_eq!(again.count(), 1, "Save is on again");
    let titles: Vec<String> = requests
        .take_toasts()
        .into_iter()
        .map(|t| t.title)
        .collect();
    assert_eq!(titles, ["Could not save"]);
}

#[test]
fn empty_failed_and_esc_close() {
    let mut h = harness("lucid-dark", WIDE, Some(r#"{"ok":true,"data":[]}"#));
    open_panel(&mut h);
    h.get_by_label_contains("No automations yet.");
    h.key_press(Key::Escape);
    h.run();
    assert!(h.query_by_label("Scheduled automations").is_none());
    assert!(
        h.get_by_label("More").is_focused(),
        "focus returns to the opener"
    );

    let mut h = harness("lucid-dark", WIDE, None);
    open_panel(&mut h);
    h.get_by_label_contains("Could not read the automations.");
}

#[test]
fn goal_keeps_its_line_breaks() {
    let mut h = harness("lucid-dark", WIDE, Some(AUTOMATIONS));
    open_panel(&mut h);
    h.get_by_label("Goal").focus();
    h.run();
    h.get_by_label("Goal").type_text("Audit deps");
    h.key_press(Key::Enter);
    h.get_by_label("Goal").type_text("then file issues");
    h.run();
    h.get_by_label("Save automation").click();
    h.run();
    let (_, body) = posts(&h).pop().expect("post");
    assert_eq!(body["goal"], "Audit deps\nthen file issues");
}

#[test]
fn a_long_automation_list_scrolls_to_its_last_row() {
    let rows: Vec<String> = (0..40)
        .map(|n| {
            format!(
                r#"{{"id":"r{n}","goal":"Automation {n}","cadence":{{"kind":"interval","everyMin":60}},"enabled":false,"createdAt":0}}"#
            )
        })
        .collect();
    let body: &'static str =
        Box::leak(format!(r#"{{"ok":true,"data":[{}]}}"#, rows.join(",")).into_boxed_str());
    let mut h = harness("lucid-dark", NARROW, Some(body));
    open_panel(&mut h);
    h.get_by_label("Automation 39").scroll_to_me();
    h.run();
    let last = h.get_by_label("Automation 39").rect();
    assert!(
        last.bottom() <= NARROW.y,
        "the last row sits below the window: {last:?}"
    );
}

#[test]
fn a_long_goal_keeps_save_inside_the_window() {
    let mut h = harness("lucid-dark", NARROW, Some(AUTOMATIONS));
    open_panel(&mut h);
    h.get_by_label("Goal").focus();
    h.run();
    h.get_by_label("Goal")
        .type_text(&"one more step\n".repeat(60));
    h.run();
    let save = h.get_by_label("Save automation").rect();
    assert!(save.bottom() <= NARROW.y, "{save:?}");
}

#[test]
fn a_second_press_takes_no_second_automation() {
    let mut h = harness("lucid-dark", WIDE, Some(AUTOMATIONS));
    open_panel(&mut h);
    double_press::one_each(&mut h, "Delete", |h| {
        let deleted = |p: &&(String, serde_json::Value)| p.0 == "/api/automations/delete";
        posts(h).iter().filter(deleted).count()
    });
}
