// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The lane card's transcript, progress strip and copy against a fake engine that answers the real route shapes
//! (`native/fixtures/lucid-ui/fleet/lane/`): snapshot evidence and a box audit in Lucid Dark and Lucid Light,
//! wide and narrow, and the backfill, follow and chevron behavior.

use std::sync::{Arc, Mutex};

use egui::{OutputCommand, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, Method, Requests, fleet,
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
const BOARDS_NONE: &str = include_str!("../../../fixtures/lucid-ui/fleet/boards_none.json");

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
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.asked.lock().expect("lock").push(call.path.clone());
        if call.method == Method::Post {
            let body =
                serde_json::from_str(call.body.as_deref().unwrap_or("null")).expect("json body");
            self.posts
                .lock()
                .expect("lock")
                .push((call.path.clone(), body));
            let r = match call.path.as_str() {
                "/api/fleet/queue/peek" | "/api/fleet/queue/take" => ITEM,
                "/api/fleet/spawn" => SPAWNED,
                "/api/fleet/prompt" => STREAM,
                "/api/interject" => r#"{"ok":true,"data":{"pending":1}}"#,
                _ => OK,
            };
            reply(Ok(r.to_owned()));
            return;
        }
        let t_a = self.t_a.as_deref().unwrap_or(T_A);
        let body = match call.path.as_str() {
            "/api/fleet/status" => Some(STATUS),
            "/api/fleet/boards" => Some(BOARDS_NONE),
            "/api/fleet/transcript?laneId=lane-a" => Some(t_a),
            "/api/fleet/transcript?laneId=lane-b" => Some(T_B),
            "/api/fleet/transcript?laneId=lane-d" => Some(T_D),
            "/api/fleet/transcript?laneId=lane-e" => Some(T_EMPTY),
            _ => None,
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
    palette: &'static Palette,
    applied: bool,
    /// URLs the area asked to open through `AreaCtx::open_external`.
    opened: Vec<String>,
}

fn harness(theme_id: &str, size: Vec2) -> Harness<'static, State> {
    let palette = theme::palette(theme_id).expect("theme");
    let state = State {
        area: fleet::area(),
        engine: FakeEngine::default(),
        palette,
        applied: false,
        opened: Vec::new(),
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut State| {
            let requests = Requests::default();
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
    );
    h.run();
    h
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
    h.run();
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

#[test]
fn lane_keeps_following_within_28_px_of_the_end() {
    let mut h = harness("lucid-dark", WIDE);
    // Open diffs make the pane scroll; it follows to the end.
    h.get_by_label("edit: Editing src/routes/users.ts").click();
    h.run();
    h.get_by_label("bash: Running the route tests").click();
    h.run();
    // A small scroll up, inside the lane's at-the-end distance (28 px).
    let at = h.get_by_label("api-server").rect().center() + egui::vec2(60.0, 120.0);
    h.hover_at(at);
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 12.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
    });
    for _ in 0..8 {
        h.step();
    }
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
