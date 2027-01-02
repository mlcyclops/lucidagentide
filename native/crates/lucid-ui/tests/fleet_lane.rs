// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The lane card's transcript, progress strip and copy against a fake engine that answers the real route shapes
//! (`native/fixtures/lucid-ui/fleet/lane/`): snapshot evidence and a box audit in Lucid Dark and Lucid Light,
//! wide and narrow, and the backfill, follow and chevron behavior.

mod unlocked;

use std::sync::{Arc, Mutex};

use egui::{OutputCommand, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, EngineStream, Method, Requests,
    StreamCall, StreamSink, fleet,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);

const STATUS: &str = include_str!("../../../fixtures/lucid-ui/fleet/lane/status.json");
const T_A: &str = include_str!("../../../fixtures/lucid-ui/fleet/lane/transcript_a.json");
const T_B: &str = include_str!("../../../fixtures/lucid-ui/fleet/lane/transcript_b.json");
const T_D: &str = include_str!("../../../fixtures/lucid-ui/fleet/lane/transcript_d.json");
const T_EMPTY: &str = include_str!("../../../fixtures/lucid-ui/fleet/lane/transcript_empty.json");
/// Free layout: each card keeps its natural height, so a transcript reads whole.
const BOARDS_FREE: &str = include_str!("../../../fixtures/lucid-ui/fleet/lane/boards_free.json");

const EDIT_CHIP: &str = "bash: Running the route tests";

const ITEM: &str = r#"{"ok":true,"data":{"ok":true,"item":{"text":"Write the docs for the users route, all of them","images":[]}}}"#;
const OK: &str = r#"{"ok":true,"data":{"ok":true}}"#;
const SPAWNED: &str = r#"{"ok":true,"data":{"ok":true,"lane":{"id":"lane-p","cwd":"/home/alex/projects/api.lucid-worktrees/api-server-push-1"},"worktree":{"branch":"lucid/api-server-push-1","path":"/home/alex/projects/api.lucid-worktrees/api-server-push-1"}}}"#;
const STREAM: &str = "{\"type\":\"token\",\"text\":\"On it.\"}\n{\"type\":\"done\"}\n";

/// Answers each GET from the fixtures and each POST from the route table above, synchronously, and records
/// the paths asked and the POST bodies.
#[derive(Debug, Default)]
struct FakeEngine {
    asked: Arc<Mutex<Vec<String>>>,
    posts: Arc<Mutex<Vec<(String, serde_json::Value)>>>,
    /// lane-a's transcript when a test swaps it (a new turn landed); the fixture otherwise.
    t_a: Option<String>,
    /// The status reply when a test swaps it; the fixture otherwise.
    status: Option<String>,
    /// The new lane's prompt reply when a test swaps it; a clean stream otherwise.
    prompt: Option<&'static str>,
    /// Hold prompt replies for the test to answer later (the pushed turn still runs).
    defer: bool,
    /// Hold transcript replies too (a test lands them on a frame of its choosing).
    defer_reads: bool,
    /// Holds status reads.
    defer_status: bool,
    deferred: Deferred,
    /// Spawns so far: the n-th new lane is `lane-p` then `lane-p2`, `lane-p3`.
    spawns: Mutex<usize>,
    /// The open lane watches, by lane.
    watches: Mutex<Vec<(String, StreamSink)>>,
}

/// Held replies (not `Debug` themselves).
#[derive(Default)]
struct Deferred(Mutex<Vec<EngineReply>>);

impl std::fmt::Debug for Deferred {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Deferred")
    }
}

impl Engine for FakeEngine {
    fn stream(&self, call: StreamCall) -> EngineStream {
        let (stream, sink) = EngineStream::new();
        if let StreamCall::Lines { path, body } = call {
            assert_eq!(path, "/api/fleet/watch", "the only stream a card opens");
            let body: serde_json::Value = serde_json::from_str(&body).expect("json body");
            let lane = body["laneId"].as_str().expect("a lane").to_owned();
            self.watches.lock().expect("lock").push((lane, sink));
        }
        stream
    }

    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.asked.lock().expect("lock").push(call.path.clone());
        if call.method == Method::Post {
            let body =
                serde_json::from_str(call.body.as_deref().unwrap_or("null")).expect("json body");
            self.posts
                .lock()
                .expect("lock")
                .push((call.path.clone(), body));
            if call.path == "/api/fleet/prompt" && self.defer {
                self.deferred.0.lock().expect("lock").push(reply);
                return;
            }
            let r = match call.path.as_str() {
                "/api/fleet/queue/peek" | "/api/fleet/queue/take" => ITEM.to_owned(),
                "/api/fleet/spawn" => {
                    let mut n = self.spawns.lock().expect("lock");
                    *n += 1;
                    if *n == 1 {
                        SPAWNED.to_owned()
                    } else {
                        SPAWNED.replace(r#""id":"lane-p""#, &format!(r#""id":"lane-p{n}""#))
                    }
                }
                "/api/fleet/prompt" => self.prompt.unwrap_or(STREAM).to_owned(),
                // A document the system's viewer may get, once the user allowed its path.
                "/api/chat/file-link" => {
                    let asked = self.posts.lock().expect("lock");
                    let confirmed = asked.last().expect("this one").1["confirmedPath"] == DRAFT;
                    serde_json::json!({ "ok": true, "data":
                        { "path": DRAFT, "document": true, "outside": false, "confirmed": confirmed } })
                    .to_string()
                }
                "/api/interject" => r#"{"ok":true,"data":{"pending":1}}"#.to_owned(),
                _ => OK.to_owned(),
            };
            reply(Ok(r));
            return;
        }
        let t_a = self.t_a.as_deref().unwrap_or(T_A);
        if self.defer_reads && call.path.starts_with("/api/fleet/transcript") {
            self.deferred.0.lock().expect("lock").push(Box::new({
                let path = call.path;
                let t_a = self.t_a.clone();
                move |_: Result<String, EngineError>| {
                    let body = match path.as_str() {
                        "/api/fleet/transcript?laneId=lane-a" => t_a.as_deref().unwrap_or(T_A),
                        "/api/fleet/transcript?laneId=lane-b" => T_B,
                        "/api/fleet/transcript?laneId=lane-d" => T_D,
                        _ => T_EMPTY,
                    };
                    reply(Ok(body.to_owned()));
                }
            }));
            return;
        }
        let status = self.status.as_deref().unwrap_or(STATUS);
        if self.defer_status && call.path == "/api/fleet/status" {
            let body = status.to_owned();
            self.deferred
                .0
                .lock()
                .expect("lock")
                .push(Box::new(move |_| reply(Ok(body))));
            return;
        }
        let body = match call.path.as_str() {
            "/api/fleet/status" => Some(status),
            "/api/fleet/boards" => Some(BOARDS_FREE),
            "/api/fleet/transcript?laneId=lane-a" => Some(t_a),
            "/api/fleet/transcript?laneId=lane-b" => Some(T_B),
            "/api/fleet/transcript?laneId=lane-d" => Some(T_D),
            "/api/fleet/transcript?laneId=lane-e" => Some(T_EMPTY),
            p => unlocked::settings(p),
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

/// A fixed wall clock (epoch ms), so the quiet chip and other ages stay put.
fn clock() -> f64 {
    1_766_300_430_000.0
}

struct State {
    area: Box<dyn Area>,
    engine: FakeEngine,
    palette: &'static Palette,
    applied: bool,
    /// URLs the area asked to open through `AreaCtx::open_external`.
    opened: Vec<String>,
}

fn harness(theme_id: &str, size: Vec2) -> Harness<'static, State> {
    let mut h = unsettled(theme_id, size);
    h.run();
    h
}

/// The harness before its first frame: cards still change height as transcripts land.
fn unsettled(theme_id: &str, size: Vec2) -> Harness<'static, State> {
    with_engine(theme_id, size, FakeEngine::default())
}

/// [`unsettled`] over a given engine.
fn with_engine(theme_id: &str, size: Vec2, engine: FakeEngine) -> Harness<'static, State> {
    stepped(theme_id, size, engine, 0.25)
}

/// [`with_engine`] with `dt` seconds between frames.
fn stepped(theme_id: &str, size: Vec2, engine: FakeEngine, dt: f32) -> Harness<'static, State> {
    let palette = theme::palette(theme_id).expect("theme");
    let state = State {
        area: fleet::area_at(clock),
        engine,
        palette,
        applied: false,
        opened: Vec::new(),
    };
    Harness::builder()
        .with_size(size)
        .with_step_dt(dt)
        .build_ui_state(
            |ui, s: &mut State| {
                let requests = Requests::default();
                if !lucid_ui_kit::look::enabled(ui.ctx()) {
                    lucid_ui_kit::look::enable(ui.ctx());
                    ui.ctx().request_repaint();
                    return;
                }
                if !s.applied {
                    theme::apply(ui.ctx(), s.palette);
                    s.applied = true;
                }
                let ctx = AreaCtx::new(s.palette, &requests, &s.engine);
                egui::Frame::new()
                    .fill(s.palette.color("bg-1").unwrap_or_default())
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        s.area.ui(ui, &ctx);
                    });
                s.opened.extend(requests.take_external());
            },
            state,
        )
}

fn reads(h: &Harness<'_, State>, lane: &str) -> usize {
    let path = format!("/api/fleet/transcript?laneId={lane}");
    h.state()
        .engine
        .asked
        .lock()
        .expect("lock")
        .iter()
        .filter(|p| **p == path)
        .count()
}

fn evidence(theme_id: &str, tag: &str) {
    let size = if tag == "wide" { WIDE } else { NARROW };
    let name = format!("FLEET-709-after-{theme_id}-{tag}");
    let mut h = harness(theme_id, size);
    h.get_by_label(EDIT_CHIP).click();
    h.run();
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
}

#[test]
fn lane_transcript_lucid_dark_wide() {
    evidence("lucid-dark", "wide");
}

#[test]
fn lane_transcript_lucid_dark_narrow() {
    evidence("lucid-dark", "narrow");
}

#[test]
fn lane_transcript_lucid_light_wide() {
    evidence("lucid-light", "wide");
}

#[test]
fn lane_transcript_lucid_light_narrow() {
    evidence("lucid-light", "narrow");
}

#[test]
fn lane_states_show_as_the_engine_reports_them() {
    let h = harness("lucid-dark", WIDE);
    // FLEET-710: a fresh lane says so; a working lane with no turns says it works.
    h.get_by_label("No output yet - prompt this agent below.");
    h.get_by_label("Working on a turn. Its output shows here as it arrives\u{2026}");
    // FLEET-083: the write wait line.
    h.get_by_label("Waiting for api-server to finish with src/routes/users.ts");
    // FLEET-877: an open call gone flat is named in the quiet default.
    h.get_by_label("waiting on bash for 2 m");
    // Quiet detail hides the progress line and the signal (`.lane-progress.quiet`).
    assert!(h.query_by_label_contains("last signal").is_none());
    assert!(h.query_by_label_contains("step 2").is_none());
    // FLEET-080: a dead process shows the red pill and the restart.
    h.get_by_label("process exited");
    h.get_by_label("Restart this agent");
    // FLEET-730: the error line of a failed turn.
    h.get_by_label("agent process exited (code 137)");
    // FLEET-722: a quiet working lane shows no strip.
    assert!(h.query_by_label("alive, streaming").is_none());
}

#[test]
fn lane_chip_open_survives_polls_and_nothing_paints_twice() {
    let mut h = harness("lucid-dark", WIDE);
    let prompts = h.query_all_by_label("Copy this prompt").count();
    assert_eq!(h.query_all_by_label("Copy this reply").count(), 3);
    h.get_by_label(EDIT_CHIP).click();
    h.run();
    // FLEET-721: a chip with no code shows its command once opened.
    h.get_by_label("bun test routes");
    // 10 s of polls: followed lanes are read again, the open chevron stays open, no turn is added twice.
    for _ in 0..40 {
        h.step();
    }
    h.get_by_label("bun test routes");
    assert_eq!(h.query_all_by_label("Copy this reply").count(), 3);
    assert_eq!(h.query_all_by_label("Copy this prompt").count(), prompts);
}

#[test]
fn lane_follows_at_most_two_busy_lanes_per_poll() {
    let mut h = harness("lucid-dark", WIDE);
    for l in ["lane-a", "lane-b", "lane-c", "lane-d", "lane-e"] {
        assert_eq!(reads(&h, l), 1, "{l} backfilled once on open");
    }
    for _ in 0..40 {
        h.step();
    }
    // Three lanes are busy; FOLLOW_MAX = 2 of them are read each poll, idle and errored lanes are not.
    let busy: usize = ["lane-a", "lane-b", "lane-c"]
        .iter()
        .map(|l| reads(&h, l) - 1)
        .sum();
    assert!((6..=8).contains(&busy), "{busy}");
    assert_eq!(reads(&h, "lane-e"), 1);
    assert_eq!(reads(&h, "lane-d"), 1);
}

/// Sends `lines` down the watch of `lane`.
fn say(h: &mut Harness<'_, State>, lane: &str, lines: &[&str]) {
    let watches = h.state().engine.watches.lock().expect("lock");
    let (_, sink) = watches
        .iter()
        .rfind(|(id, _)| id == lane)
        .expect("a watch of the lane");
    for l in lines {
        sink.line((*l).to_owned());
    }
    drop(watches);
    h.step();
    h.step();
}

#[test]
fn lane_shows_the_running_turn_as_it_streams_and_settles_it_from_the_record() {
    let mut h = harness("lucid-dark", WIDE);
    let held: Vec<String> = {
        let w = h.state().engine.watches.lock().expect("lock");
        w.iter().map(|(id, _)| id.clone()).collect()
    };
    assert_eq!(held, ["lane-a", "lane-b"], "two busy lanes, one watch each");
    say(
        &mut h,
        "lane-a",
        &[
            r#"{"type":"thinking","text":"The schema first."}"#,
            r#"{"type":"tool","id":"t1","name":"read","detail":"src/schema.ts","status":"open"}"#,
            r#"{"type":"token","text":"Now the "}"#,
        ],
    );
    h.get_by_label("The schema first.");
    h.get_by_label("Now the ");
    say(
        &mut h,
        "lane-a",
        &[
            r#"{"type":"tool","id":"t1","name":"read","detail":"src/schema.ts","status":"done","elapsedMs":1200}"#,
            r#"{"type":"token","text":"handler."}"#,
        ],
    );
    h.get_by_label("Now the handler.");
    // Until then the polls leave the record alone: it holds this turn's prompt and calls already.
    let before = reads(&h, "lane-a");
    for _ in 0..40 {
        h.step();
    }
    assert_eq!(reads(&h, "lane-a"), before, "nothing shows twice");
    // The turn ends: the record is read, and what streamed makes room for it.
    say(&mut h, "lane-a", &[r#"{"type":"done"}"#]);
    h.run();
    assert!(reads(&h, "lane-a") > before);
    assert!(h.query_by_label("Now the handler.").is_none());
}

/// A turn while it runs: what it thinks, the call it made and the one it waits on, and the text so far.
fn live_evidence(theme_id: &str, tag: &str) {
    let size = if tag == "wide" { WIDE } else { NARROW };
    let name = format!("FLEET-711-after-{theme_id}-{tag}");
    let mut h = harness(theme_id, size);
    say(
        &mut h,
        "lane-b",
        &[
            r#"{"type":"thinking","text":"The schema first, then the page that reads it."}"#,
            r#"{"type":"tool","id":"t1","name":"read","detail":"src/schema.ts","status":"done","elapsedMs":1200}"#,
            r#"{"type":"tool","id":"t2","name":"bash","detail":"bun test settings","status":"open"}"#,
            r#"{"type":"token","text":"The overlay reads its **theme** from `settings.ts` now"}"#,
        ],
    );
    h.get_by_label_contains("The overlay reads its");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
}

#[test]
fn lane_live_turn_lucid_dark_wide() {
    live_evidence("lucid-dark", "wide");
}

#[test]
fn lane_live_turn_lucid_dark_narrow() {
    live_evidence("lucid-dark", "narrow");
}

#[test]
fn lane_live_turn_lucid_light_wide() {
    live_evidence("lucid-light", "wide");
}

#[test]
fn lane_live_turn_lucid_light_narrow() {
    live_evidence("lucid-light", "narrow");
}

#[test]
fn lane_copy_buttons_copy_plain_text() {
    let mut h = harness("lucid-dark", WIDE);
    let copied = |h: &Harness<'_, State>| {
        h.output()
            .platform_output
            .commands
            .iter()
            .find_map(|c| match c {
                OutputCommand::CopyText(t) => Some(t.clone()),
                _ => None,
            })
    };
    h.get_all_by_label("Copy this reply")
        .next()
        .expect("reply")
        .click();
    h.step();
    let reply = copied(&h).expect("copied");
    assert!(reply.starts_with("Added `GET /users`"), "{reply}");
    assert!(!reply.contains("[ran:"));
    h.get_all_by_label("Copy this agent's transcript")
        .next()
        .expect("copy all")
        .click();
    h.step();
    let all = copied(&h).expect("copied");
    assert!(all.starts_with("[user]\nAdd a users route"), "{all}");
    assert!(all.contains("[ran: edit] src/routes/users.ts\n  -export const routes = [posts];"));
    assert!(all.contains("[thinking]\n  The router lives"));
}

fn posts(h: &Harness<'_, State>) -> Vec<(String, serde_json::Value)> {
    h.state().engine.posts.lock().expect("lock").clone()
}

/// Scrolls lane-a's transcript up by `px` with the mouse wheel over it.
fn scroll_up(h: &mut Harness<'_, State>, px: f32) {
    let at = h.get_by_label("api-server").rect().center() + egui::vec2(60.0, 120.0);
    h.hover_at(at);
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, px),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
    });
    for _ in 0..8 {
        h.step();
    }
}

#[test]
fn lane_catch_up_buttons_show_only_when_scrolled_up() {
    let mut h = harness("lucid-dark", WIDE);
    assert!(
        h.query_by_label("Jump to the end").is_none(),
        "at the bottom"
    );
    scroll_up(&mut h, 400.0);
    h.get_by_label("Jump to the end");
    h.hover_at(egui::pos2(2.0, 2.0));
    for _ in 0..3 {
        h.step();
    }
    let report = audit_harness(&h);
    assert!(report.is_clean(), "scrolled pane: {report:?}");
    h.snapshot_options(
        "FLEET-086-after-lucid-dark-wide",
        &SnapshotOptions::new().output_path(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../docs/parity/evidence"
        )),
    );
    h.get_by_label("Down one page").click();
    for _ in 0..8 {
        h.step();
    }
    scroll_up(&mut h, 400.0);
    h.get_by_label("Jump to the end").click();
    for _ in 0..4 {
        h.step();
    }
    assert!(
        h.query_by_label("Jump to the end").is_none(),
        "back at the bottom"
    );
}

#[test]
fn lane_queue_remove_and_reorder_post_and_update_optimistically() {
    let mut h = harness("lucid-dark", WIDE);
    h.get_by_label("Move staged prompt 1 down").click();
    h.run();
    // Away from the button, so its tooltip does not cover the next one.
    h.hover_at(egui::pos2(2.0, 2.0));
    h.run();
    h.get_by_label("Remove staged prompt 2").click();
    // Before the next poll.
    h.run_steps(2);
    let p = posts(&h);
    assert_eq!(p[0].0, "/api/fleet/queue/move");
    assert_eq!(
        p[0].1,
        serde_json::json!({ "laneId": "lane-a", "index": 0, "dir": 1 })
    );
    assert_eq!(p[1].0, "/api/fleet/queue/remove");
    assert_eq!(
        p[1].1,
        serde_json::json!({ "laneId": "lane-a", "index": 1 })
    );
    assert!(
        h.query_by_label("Remove staged prompt 2").is_none(),
        "optimistic until the next poll"
    );
}

#[test]
fn lane_update_loads_the_composer_and_never_overwrites_a_draft() {
    let mut h = harness("lucid-dark", WIDE);
    h.get_by_label("Update staged prompt 1").click();
    h.run();
    assert_eq!(posts(&h)[0].0, "/api/fleet/queue/take");
    let field = h
        .get_all_by_label("Prompt this agent")
        .next()
        .expect("field");
    assert_eq!(
        field.value().as_deref(),
        Some("Write the docs for the users route, all of them")
    );
    h.get_by_label("Update staged prompt 1").click();
    h.run();
    h.get_by_label("Update never overwrites a draft. Send, stage or clear this agent's composer, then press Update.");
    assert_eq!(posts(&h).len(), 1, "refused before any POST");
}

#[test]
fn lane_push_now_spawns_prompts_then_unstages() {
    let mut h = harness("lucid-dark", WIDE);
    h.get_by_label("Push staged prompt 1 to a new parallel agent on its own worktree")
        .click();
    for _ in 0..6 {
        h.step();
    }
    let p = posts(&h);
    let paths: Vec<&str> = p.iter().map(|(a, _)| a.as_str()).collect();
    assert_eq!(
        paths,
        [
            "/api/fleet/queue/peek",
            "/api/fleet/spawn",
            "/api/fleet/prompt",
            "/api/fleet/queue/remove"
        ]
    );
    assert_eq!(p[1].1["cwd"], "/home/alex/projects/api");
    assert_eq!(p[1].1["name"], "api-server-push-1");
    assert_eq!(p[1].1["model"], "claude-sonnet");
    let prompt = p[2].1["text"].as_str().expect("text");
    assert!(
        prompt.starts_with("[LUCID parallel push] Another agent (agent \"api-server\")"),
        "{prompt}"
    );
    assert!(prompt.ends_with("\n\nWrite the docs for the users route, all of them"));
    assert_eq!(
        p[3].1["expect"],
        "Write the docs for the users route, all of them"
    );
    h.get_by_label_contains(
        "by a new agent, api-server-push-1, in its own worktree (branch lucid/api-server-push-1).",
    );
}

/// Opens the staged item menu on `label` and picks `item`.
fn menu_pick(h: &mut Harness<'_, State>, label: &str, item: &str) {
    h.hover_at(egui::pos2(2.0, 2.0));
    for _ in 0..3 {
        h.step();
    }
    h.get_by_label_contains(label).click_secondary();
    for _ in 0..3 {
        h.step();
    }
    h.get_by_label(item).click();
    for _ in 0..4 {
        h.step();
    }
}

#[test]
fn lane_staged_menu_copies_and_steers() {
    let mut h = harness("lucid-dark", WIDE);
    menu_pick(&mut h, "Write the docs", "Copy prompt");
    h.get_by_label("Copied. Paste it into any prompt bar.");
    // The item with images offers no steer (text only).
    h.hover_at(egui::pos2(2.0, 2.0));
    h.step();
    h.get_by_label_contains("Add rate limiting")
        .click_secondary();
    for _ in 0..3 {
        h.step();
    }
    h.get_by_label("Copy prompt");
    assert!(h.query_by_label("Steer running turn").is_none());
    h.key_press(egui::Key::Escape);
    menu_pick(&mut h, "Write the docs", "Steer running turn");
    let p = posts(&h);
    let paths: Vec<&str> = p.iter().map(|(a, _)| a.as_str()).collect();
    assert_eq!(
        paths,
        [
            "/api/fleet/queue/peek",
            "/api/fleet/queue/peek",
            "/api/interject",
            "/api/fleet/queue/remove"
        ]
    );
    assert_eq!(
        p[2].1,
        serde_json::json!({ "target": "lane-a", "text": "Write the docs for the users route, all of them", "live": true })
    );
}

#[test]
fn lane_reply_links_go_through_open_external() {
    let mut h = harness("lucid-dark", WIDE);
    let opened_by_egui = |h: &Harness<'_, State>| {
        h.output()
            .platform_output
            .commands
            .iter()
            .any(|c| matches!(c, egui::OutputCommand::OpenUrl(_)))
    };
    h.get_by_label("mail us").click();
    h.step();
    assert!(!opened_by_egui(&h), "egui never opens a reply link itself");
    h.step();
    assert!(
        h.state().opened.is_empty(),
        "mailto is refused by the policy"
    );
    h.get_by_label("the guide").click();
    h.step();
    assert!(!opened_by_egui(&h));
    h.step();
    assert_eq!(h.state().opened, ["https://example.com/guide"]);
}

/// The document the engine names in lane-a's folder.
const DRAFT: &str = "/work/lane-a/draft.docx";

/// The window with a link to [`DRAFT`] in lane-a's card, pressed, and the paths the system was handed.
fn asked_about_a_document(size: Vec2) -> (Harness<'static, State>, Arc<Mutex<Vec<String>>>) {
    let reply =
        r#"{"ok":true,"data":{"turns":[{"role":"assistant","text":"[the draft](draft.docx)"}]}}"#;
    let engine = FakeEngine {
        t_a: Some(reply.to_owned()),
        ..FakeEngine::default()
    };
    let mut h = with_engine("lucid-dark", size, engine);
    let system = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&system);
    lucid_ui::areas::preview::Desktop {
        views: None,
        show_in_folder: Arc::new(|_| false),
        open_file: Arc::new(move |path| {
            log.lock().expect("log").push(path.to_owned());
            true
        }),
    }
    .install(&h.ctx);
    h.run();
    h.get_by_label("the draft").click();
    h.run_steps(6);
    (h, system)
}

#[test]
fn a_document_of_a_lane_asks_in_its_own_folder_and_then_opens() {
    for size in [WIDE, NARROW] {
        let (mut h, system) = asked_about_a_document(size);
        h.get_by_label(DRAFT);
        let report = audit_harness(&h);
        assert!(report.is_clean(), "{report:?}");
        h.get_by_label("Open once").click();
        for _ in 0..200 {
            h.run_steps(2);
            if !system.lock().expect("log").is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(*system.lock().expect("log"), [DRAFT]);
        assert!(h.query_by_label("Open once").is_none());
        let posts = h.state().engine.posts.lock().expect("lock");
        let links: Vec<_> = posts
            .iter()
            .filter(|(p, _)| p == "/api/chat/file-link")
            .map(|(_, body)| body.clone())
            .collect();
        let asked = serde_json::json!({ "href": "draft.docx", "laneId": "lane-a" });
        let mut allowed = asked.clone();
        allowed["confirmedPath"] = DRAFT.into();
        assert_eq!(links, [asked, allowed]);
    }
}

#[test]
fn a_question_about_a_document_goes_with_its_lane() {
    let (mut h, system) = asked_about_a_document(WIDE);
    h.get_by_label("Open once");
    let mut status: serde_json::Value = serde_json::from_str(STATUS).expect("status");
    let lanes = status["data"]["lanes"].as_array_mut().expect("lanes");
    lanes.retain(|l| l["id"] != "lane-a");
    h.state_mut().engine.status = Some(status.to_string());
    h.run_steps(20);
    assert!(h.query_by_label("Open once").is_none());
    assert!(system.lock().expect("log").is_empty());
}

/// Turns the wheel by `points` over the first lane's output (up is positive).
fn wheel(h: &mut Harness<'_, State>, points: f32) {
    let at = h.get_by_label("api-server").rect().center() + egui::vec2(60.0, 120.0);
    h.hover_at(at);
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, points),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
    });
    for _ in 0..8 {
        h.step();
    }
}

#[test]
fn lane_keeps_following_within_28_px_of_the_end() {
    let mut h = harness("lucid-dark", WIDE);
    // Open diffs make the pane scroll; it follows to the end.
    // The edit row starts above the pane's top, and egui gives a row out of sight no node.
    wheel(&mut h, 400.0);
    h.get_by_label("edit: Editing src/routes/users.ts").click();
    h.run();
    wheel(&mut h, -4000.0);
    h.get_by_label("bash: Running the route tests").click();
    h.run();
    wheel(&mut h, -4000.0);
    // A small scroll up, inside the lane's at-the-end distance (28 px).
    wheel(&mut h, 12.0);
    assert!(
        h.query_by_label("Jump to the end").is_none(),
        "12 px is still at the end"
    );
    // A new turn lands on the next followed read: the pane follows it.
    h.state_mut().engine.t_a = Some(T_A.replace(
        "]}}",
        r#",{"role":"user","text":"Now document it."},{"role":"assistant","text":"Done: README has a users section with every parameter."}]}}"#,
    ));
    for _ in 0..16 {
        h.step();
    }
    h.get_by_label("Now document it.");
    assert!(
        h.query_by_label("Jump to the end").is_none(),
        "the new turn is followed"
    );
}

#[test]
fn lane_queue_takes_no_second_press_until_the_next_status() {
    let mut h = harness("lucid-dark", WIDE);
    let removes = |h: &Harness<'_, State>| {
        posts(h)
            .iter()
            .filter(|(p, _)| p == "/api/fleet/queue/remove")
            .count()
    };
    // Enter twice on the first Remove: the row below moves into its place, and must not go too.
    h.get_by_label("Remove staged prompt 1").focus();
    h.step();
    h.key_press(egui::Key::Enter);
    h.step();
    h.key_press(egui::Key::Enter);
    h.step();
    assert_eq!(removes(&h), 1, "{:?}", posts(&h));
    // The next status (asked after the remove) lifts the hold.
    for _ in 0..12 {
        h.step();
    }
    h.hover_at(egui::pos2(2.0, 2.0));
    h.step();
    h.get_by_label("Remove staged prompt 1").click();
    for _ in 0..3 {
        h.step();
    }
    assert_eq!(removes(&h), 2, "a press after the next status goes through");
}

#[test]
fn lane_queue_press_stays_with_the_prompt_it_began_on() {
    let open = || {
        let mut h = stepped("lucid-dark", WIDE, FakeEngine::default(), 0.03);
        h.run();
        h
    };
    let polls = |h: &Harness<'_, State>| {
        let asked = h.state().engine.asked.lock().expect("lock");
        asked.iter().filter(|p| *p == "/api/fleet/status").count()
    };
    // How many frames until the next status, so that the press is short and lies around it.
    let mut h = open();
    let before = polls(&h);
    let frames = (1..4000).find(|_| {
        h.step();
        polls(&h) > before
    });
    let frames = frames.expect("a status read");
    assert!(frames > 3);
    let mut h = open();
    for _ in 0..frames - 3 {
        h.step();
    }
    let at = h.get_by_label("Remove staged prompt 1").rect().center();
    let button = |h: &mut Harness<'_, State>, pressed| {
        h.event(egui::Event::PointerMoved(at));
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    };
    button(&mut h, true);
    h.step();
    // The turn ended and the engine took the first prompt: the second one is under the pointer now.
    let first = r#"{"text":"Write the docs for the users route","images":0},"#;
    assert!(STATUS.contains(first));
    h.state_mut().engine.status = Some(STATUS.replacen(first, "", 1));
    for _ in 0..6 {
        h.step();
    }
    assert!(h.query_by_label("Remove staged prompt 2").is_none());
    let now = h.get_by_label("Remove staged prompt 1").rect().center();
    assert_eq!(now, at, "the second prompt moved up");
    button(&mut h, false);
    for _ in 0..3 {
        h.step();
    }
    assert_eq!(removes(&h), 0, "{:?}", posts(&h));
}

/// The fixture status with one more lane (a pushed one) in `state`.
fn status_with(id: &str, state: &str, turns: u32) -> String {
    STATUS.replacen(
        "\"lanes\":[",
        &format!(
            r#""lanes":[{{"id":"{id}","name":"api-server-push-1","cwd":"/home/alex/projects/api.lucid-worktrees/api-server-push-1","status":"{state}","lastActivityAt":1766300500000,"turns":{turns},"respawns":0,"queued":[],"promoted":false}},"#
        ),
        1,
    )
}

fn removes(h: &Harness<'_, State>) -> usize {
    posts(h)
        .iter()
        .filter(|(p, _)| p == "/api/fleet/queue/remove")
        .count()
}

#[test]
fn lane_pushed_item_stays_out_of_the_strip_until_the_next_status() {
    let mut h = harness("lucid-dark", WIDE);
    h.get_by_label("Push staged prompt 1 to a new parallel agent on its own worktree")
        .click();
    while removes(&h) == 0 {
        h.step();
    }
    // The remove's answer settles on the next frame. The status shown still lists the pushed item; the strip
    // does not, until a status asked after the remove lands.
    h.step();
    assert!(
        h.query_by_label("Write the docs for the users route")
            .is_none()
    );
    assert!(h.query_by_label("Remove staged prompt 2").is_none());
}

#[test]
fn lane_a_late_push_answer_settles_only_its_own_push() {
    let mut h = harness("lucid-dark", WIDE);
    h.state_mut().engine.defer = true;
    h.get_by_label("Push staged prompt 1 to a new parallel agent on its own worktree")
        .click();
    for _ in 0..4 {
        h.step();
    }
    // Push A's lane reports its turn on a status poll: A is accepted, its item leaves the queue.
    h.state_mut().engine.status = Some(status_with("lane-p", "working", 1));
    for _ in 0..24 {
        h.step();
    }
    assert_eq!(removes(&h), 1, "A accepted on the poll");
    // Push B, still waiting for its lane.
    h.hover_at(egui::pos2(2.0, 2.0));
    h.step();
    h.get_by_label("Push staged prompt 2 to a new parallel agent on its own worktree")
        .click();
    for _ in 0..4 {
        h.step();
    }
    // A's prompt reply arrives now, at the end of A's turn: it must not settle B.
    let held: Vec<EngineReply> =
        std::mem::take(&mut *h.state().engine.deferred.0.lock().expect("lock"));
    assert_eq!(held.len(), 2, "A's and B's prompts are both out");
    let mut held = held.into_iter();
    (held.next().expect("A"))(Ok(STREAM.to_owned()));
    for _ in 0..4 {
        h.step();
    }
    assert_eq!(removes(&h), 1, "B was not accepted by A's answer");
    // B's own refusal still lands as a refusal.
    (held.next().expect("B"))(Ok(
        "{\"type\":\"error\",\"message\":\"file gone\"}\n".to_owned()
    ));
    for _ in 0..4 {
        h.step();
    }
    h.get_by_label_contains("did not take the prompt: file gone");
}

#[test]
fn lane_refused_push_drops_the_turn_the_new_card_showed() {
    let mut h = harness("lucid-dark", WIDE);
    h.state_mut().engine.prompt =
        Some("{\"type\":\"ping\"}\n{\"type\":\"error\",\"message\":\"file gone\"}\n");
    h.state_mut().engine.status = Some(status_with("lane-p", "idle", 0));
    for _ in 0..12 {
        h.step();
    }
    h.get_by_label("Push staged prompt 1 to a new parallel agent on its own worktree")
        .click();
    for _ in 0..6 {
        h.step();
    }
    assert_eq!(removes(&h), 0, "a heartbeat then an error is a refusal");
    h.get_by_label_contains("did not take the prompt: file gone");
    assert!(h.query_by_label_contains("[LUCID parallel push]").is_none());
}

#[test]
fn lane_copy_and_remove_removes_only_after_the_copy() {
    let mut h = harness("lucid-dark", WIDE);
    h.get_by_label("Write the docs for the users route")
        .click_secondary();
    for _ in 0..3 {
        h.step();
    }
    h.get_by_label("Copy and remove").click();
    let (mut copied_at, mut removed_at) = (None, None);
    for step in 0..8 {
        h.step();
        let copied = h
            .output()
            .platform_output
            .commands
            .iter()
            .any(|c| matches!(c, egui::OutputCommand::CopyText(_)));
        if copied && copied_at.is_none() {
            copied_at = Some(step);
        }
        if removes(&h) > 0 && removed_at.is_none() {
            removed_at = Some(step);
        }
    }
    let (c, r) = (copied_at.expect("copied"), removed_at.expect("removed"));
    assert!(c < r, "copy on step {c}, remove on step {r}");
}

#[test]
fn lane_click_lands_on_the_frame_a_card_resizes() {
    // lane-a goes last, so its strip sits in the row below the cards that grow when their transcripts land;
    // its Remove moves on that frame. The press lands on that frame, the release on the next: the click must
    // still reach Remove.
    let mut v: serde_json::Value = serde_json::from_str(STATUS).expect("json");
    let lanes = v["data"]["lanes"].as_array_mut().expect("lanes");
    lanes.rotate_left(1);
    let mut h = with_engine(
        "lucid-dark",
        WIDE,
        FakeEngine {
            defer_reads: true,
            status: Some(v.to_string()),
            ..FakeEngine::default()
        },
    );
    h.set_size(Vec2::new(1320.0, 1000.0));
    for _ in 0..4 {
        h.step();
    }
    let before = h.get_by_label("Remove staged prompt 1").rect();
    let at = before.center();
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.hover_at(at);
    h.step();
    let held: Vec<EngineReply> =
        std::mem::take(&mut *h.state().engine.deferred.0.lock().expect("lock"));
    for r in held {
        r(Ok(String::new()));
    }
    h.event(button(true));
    h.step();
    h.event(button(false));
    for _ in 0..3 {
        h.step();
    }
    let after = h.get_by_label("Remove staged prompt 1").rect();
    assert!(
        after.top() > before.top() + 50.0,
        "the row above grew and moved Remove"
    );
    assert_eq!(removes(&h), 1, "{:?}", posts(&h));
}

#[test]
fn lane_queue_hold_outlives_a_status_asked_before_the_remove_went_out() {
    // Every frame is due for a status read, so one goes out in the click's own frame.
    let mut h = stepped("lucid-dark", WIDE, FakeEngine::default(), 3.0);
    h.run_steps(6);
    h.state_mut().engine.defer_status = true;
    // A pointer click held for a whole step is a long press to egui.
    h.get_by_label("Remove staged prompt 2").click_accesskit();
    h.run_steps(2);
    assert_eq!(posts(&h).len(), 1, "the remove went out");
    let held = std::mem::take(&mut *h.state().engine.deferred.0.lock().expect("lock"));
    assert_eq!(held.len(), 1, "one status read is out");
    for r in held {
        r(Ok(String::new()));
    }
    h.run_steps(1);
    assert!(h.query_by_label("Remove staged prompt 2").is_none());
}

/// The strip is held until a status asked after the remove lands, and that can be between the two
/// clicks of a double click: the row that moved up is still not pressed.
#[test]
fn a_status_between_two_clicks_lets_no_second_prompt_go() {
    for mouse in [true, false] {
        // Every frame is due for a status read.
        let mut h = stepped("lucid-dark", WIDE, FakeEngine::default(), 3.0);
        h.run_steps(6);
        h.ctx
            .options_mut(|o| o.input_options.max_double_click_delay = 60.0);
        let button = h.get_by_label("Remove staged prompt 1");
        let at = button.rect().center();
        if mouse {
            h.hover_at(at);
        } else {
            button.focus();
        }
        h.run_steps(2);
        let mut now = h.ctx.input(|i| i.time);
        // A frame `dt` seconds after the last one, whatever the harness's own step is.
        let mut frame = |h: &mut Harness<'static, State>, dt: f64| {
            now += dt;
            h.input_mut().time = Some(now);
            h.step();
        };
        for again in [false, true] {
            if mouse {
                h.drag_at(at);
                frame(&mut h, 1.0 / 60.0);
                h.drop_at(at);
            } else if again {
                // The key is still down: its repeat.
                h.event(egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: true,
                    modifiers: egui::Modifiers::default(),
                });
            } else {
                h.key_down(egui::Key::Enter);
            }
            frame(&mut h, 1.0 / 60.0);
            // The remove goes out and the next status, which lifts the hold, lands.
            for _ in 0..4 {
                frame(&mut h, 3.0);
            }
        }
        assert_eq!(removes(&h), 1, "mouse {mouse}");
    }
}
