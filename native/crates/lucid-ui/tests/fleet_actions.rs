// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Fleet grid's card actions and header menu against a fake engine that answers the real
//! route shapes and records every POST: snapshot evidence and a box audit in Lucid Dark and Lucid
//! Light, wide and narrow, for the cards, the risk modal, the Check in card and the More menu;
//! and the exact bodies each control sends.

mod double_press;

use std::sync::{Arc, Mutex};

use egui::{Key, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, MemPrefs, Method, Requests, fleet,
};
use lucid_ui_kit::audit::{MIN_GAP, audit_boxes, audit_harness, collect_boxes};
use lucid_ui_kit::theme::{self, Palette};
use serde_json::{Value as Json, json};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);

const STATUS: &str = include_str!("../../../fixtures/lucid-ui/fleet/actions/status_actions.json");
const BOARDS_TWO: &str = include_str!("../../../fixtures/lucid-ui/fleet/boards_two.json");

const ASKSAGE_OFF: &str = r#"{"ok":true,"data":{"configured":true,"only":false}}"#;
const ASKSAGE_ONLY: &str = r#"{"ok":true,"data":{"configured":true,"only":true}}"#;

/// 30 s after the fixture's last activity: no quiet chip on fresh lanes, "quiet 3m" on lane-4.
fn clock() -> f64 {
    1_766_300_430_000.0
}

/// One lane, with `status` and `queued` set, as a status reply.
fn one_lane(status: &str, queued: &Json) -> String {
    json!({"ok": true, "data": {"lanes": [{
        "id": "lane-9", "name": "solo", "cwd": "/w/solo", "model": "m1", "status": status,
        "lastActivityAt": 1_766_300_400_000_i64, "turns": 1, "canRetry": true, "respawns": 0,
        "autoApprove": false, "queued": queued, "openCalls": 0,
        "pendingApproval": if status == "needs-approval" { json!({"summary": "Run: ls", "kind": "bash"}) } else { Json::Null },
    }], "resources": {"cpuPct": 10, "memPct": 10, "pressurePct": 90, "sustainMs": 30000, "cpuHotMs": 0, "memHotMs": 0}}})
    .to_string()
}

/// Answers GETs from a table and every POST with `ok`, recording `(path, body)`.
#[derive(Debug)]
struct FakeEngine {
    status: String,
    /// Set by a drain: the engine has popped the queue, so the lane reads idle and empty.
    drained: Mutex<bool>,
    posts: Arc<Mutex<Vec<(String, Json)>>>,
    /// A POST route the engine refuses with "the lane is held elsewhere".
    refuse: Option<&'static str>,
    /// A POST route the engine never answers (a request still in flight).
    hold: Option<&'static str>,
    /// The `/api/asksage` answer (its `only` is the user's CUI lockdown); `None` fails the read.
    asksage: Option<&'static str>,
    /// Status polls asked so far.
    polls: Mutex<usize>,
}

impl FakeEngine {
    /// Counts a status poll; never matches, so the poll falls through to its answer.
    fn count_poll(&self) -> bool {
        *self.polls.lock().expect("lock") += 1;
        false
    }
}

impl Engine for FakeEngine {
    /// A lane watch that stays silent; the live turn has its own tests in `fleet_lane.rs`.
    fn stream(&self, _: lucid_ui::areas::StreamCall) -> lucid_ui::areas::EngineStream {
        lucid_ui::areas::EngineStream::new().0
    }

    fn call(&self, call: EngineCall, reply: EngineReply) {
        let body = match (call.method, call.path.as_str()) {
            (Method::Get, "/api/fleet/status") if self.count_poll() => unreachable!(),
            (Method::Post, path) if Some(path) == self.hold => {
                self.posts.lock().expect("lock").push((
                    path.to_owned(),
                    call.body
                        .as_deref()
                        .and_then(|b| serde_json::from_str(b).ok())
                        .unwrap_or(Json::Null),
                ));
                return;
            }
            (Method::Get, "/api/fleet/status") if *self.drained.lock().expect("lock") => {
                one_lane("done", &json!([]))
            }
            (Method::Get, "/api/fleet/status") => self.status.clone(),
            (Method::Get, "/api/fleet/boards") => BOARDS_TWO.to_owned(),
            (Method::Get, "/api/asksage") if self.asksage.is_some() => {
                self.asksage.unwrap_or_default().to_owned()
            }
            (Method::Get, "/api/managed") => {
                r#"{"ok":true,"data":{"managed":false,"asksageOnly":false}}"#.to_owned()
            }
            (Method::Get, "/api/local-providers") => {
                r#"{"ok":true,"data":{"providers":[]}}"#.to_owned()
            }
            (Method::Get, "/api/auth") => {
                r#"{"ok":true,"data":{"gateway":[],"majors":[],"others":[]}}"#.to_owned()
            }
            (Method::Post, path) => {
                let sent = call
                    .body
                    .as_deref()
                    .and_then(|b| serde_json::from_str(b).ok());
                self.posts
                    .lock()
                    .expect("lock")
                    .push((path.to_owned(), sent.unwrap_or(Json::Null)));
                if path == "/api/fleet/drain" {
                    *self.drained.lock().expect("lock") = true;
                }
                match path {
                    p if Some(p) == self.refuse => {
                        r#"{"ok":true,"data":{"ok":false,"reason":"the lane is held elsewhere"}}"#.to_owned()
                    }
                    "/api/fleet/queue/take" => {
                        r#"{"ok":true,"data":{"ok":true,"item":{"text":"","images":[{"mimeType":"image/png","data":"iVBORw0KGgo="},{"mimeType":"image/png","data":"iVBORw0KGgo="}]}}}"#.to_owned()
                    }
                    "/api/fleet/prompt" | "/api/fleet/drain" | "/api/fleet/retry" => {
                        "{\"type\":\"done\"}\n".to_owned()
                    }
                    "/api/fleet/queue/peek" => {
                        r#"{"ok":true,"data":{"ok":true,"item":{"text":"full staged text","images":[]}}}"#.to_owned()
                    }
                    _ => r#"{"ok":true,"data":{"ok":true}}"#.to_owned(),
                }
            }
            (_, other) => {
                reply(Err(EngineError::Failed(format!("unexpected {other}"))));
                return;
            }
        };
        reply(Ok(body));
    }

    fn is_running(&self) -> bool {
        true
    }
}

struct State {
    area: Box<dyn Area>,
    prefs: MemPrefs,
    engine: FakeEngine,
    palette: &'static Palette,
    applied: bool,
}

fn harness(theme_id: &str, size: Vec2, status: String) -> Harness<'static, State> {
    harness_with(theme_id, size, status, Some(ASKSAGE_OFF))
}

fn harness_with(
    theme_id: &str,
    size: Vec2,
    status: String,
    asksage: Option<&'static str>,
) -> Harness<'static, State> {
    let palette = theme::palette(theme_id).expect("theme");
    let state = State {
        area: fleet::area_at(clock),
        // The tab row is open, as for someone who made boards here before.
        prefs: MemPrefs::from_entries(
            [("lucid.fleetBoardsOpen".to_owned(), "1".to_owned())].into(),
        ),
        engine: FakeEngine {
            status,
            drained: Mutex::default(),
            posts: Arc::default(),
            refuse: None,
            hold: None,
            asksage,
            polls: Mutex::default(),
        },
        palette,
        applied: false,
    };
    let mut h = Harness::builder()
        .with_size(size)
        .with_max_steps(8)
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
                let ctx = AreaCtx::new(s.palette, &requests, &s.engine).with_prefs(&s.prefs);
                egui::Frame::new()
                    .fill(s.palette.color("bg-1").unwrap_or_default())
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        s.area.ui(ui, &ctx);
                    });
            },
            state,
        );
    h.run();
    h
}

/// Runs until a request or a dialog that just came up takes input.
fn settle(h: &mut Harness<'static, State>) {
    h.run_steps(4);
    h.run();
}

fn posts(h: &Harness<'_, State>) -> Vec<(String, Json)> {
    // The dock prunes its boards to the live agents on its own; these tests read the card writes.
    let all = h.state().engine.posts.lock().expect("lock").clone();
    all.into_iter()
        .filter(|(p, _)| p != "/api/fleet/boards/prune")
        .collect()
}

/// The screen a test opens before its snapshot.
#[derive(Clone, Copy)]
enum Screen {
    Cards,
    Risk,
    CheckIn,
    More,
}

fn evidence(row: &str, theme_id: &str, tag: &str, screen: Screen) {
    let size = if tag == "wide" { WIDE } else { NARROW };
    let name = format!("FLEET-{row}-after-{theme_id}-{tag}");
    let mut h = harness(theme_id, size, STATUS.to_owned());
    let label = match screen {
        Screen::Cards => None,
        Screen::Risk => Some("Full auto-mode"),
        Screen::CheckIn => Some("Check in"),
        Screen::More => Some("More"),
    };
    if let Some(l) = label {
        h.get_all_by_label(l).next().expect(l).click();
        settle(&mut h);
    }
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
    // An open menu or modal floats over the cards, which the audit reads as an overlap:
    // its own controls are audited against each other, and the cards by the Cards screen.
    let menu: &[&str] = match screen {
        Screen::More => &[
            "Orbit view",
            "Visualize",
            "Side by side",
            "Grid of four",
            "Focus one",
            "Free layout",
            "Group by repo",
            "New board",
        ],
        Screen::Risk => &[
            "\"Cancel\"",
            "\"Accept risk and enable\"",
            "\"Apply to all agents, including new ones\"",
        ],
        _ => &[],
    };
    let report = if menu.is_empty() {
        audit_harness(&h)
    } else {
        let boxes: Vec<_> = collect_boxes(&h)
            .into_iter()
            .filter(|b| menu.iter().any(|m| b.name.contains(m)))
            .map(|mut b| {
                b.parent = None;
                b
            })
            .collect();
        assert!(boxes.len() >= 2, "{name}: menu items shown");
        audit_boxes(&boxes, MIN_GAP)
    };
    assert!(report.is_clean(), "{name}: {report:?}");
}

#[test]
fn actions_cards_lucid_dark_wide() {
    evidence("078", "lucid-dark", "wide", Screen::Cards);
}
#[test]
fn actions_cards_lucid_dark_narrow() {
    evidence("078", "lucid-dark", "narrow", Screen::Cards);
}
#[test]
fn actions_cards_lucid_light_wide() {
    evidence("078", "lucid-light", "wide", Screen::Cards);
}
#[test]
fn actions_cards_lucid_light_narrow() {
    evidence("078", "lucid-light", "narrow", Screen::Cards);
}
#[test]
fn actions_risk_lucid_dark_wide() {
    evidence("073", "lucid-dark", "wide", Screen::Risk);
}
#[test]
fn actions_risk_lucid_dark_narrow() {
    evidence("073", "lucid-dark", "narrow", Screen::Risk);
}
#[test]
fn actions_risk_lucid_light_wide() {
    evidence("073", "lucid-light", "wide", Screen::Risk);
}
#[test]
fn actions_risk_lucid_light_narrow() {
    evidence("073", "lucid-light", "narrow", Screen::Risk);
}
#[test]
fn actions_checkin_lucid_dark_wide() {
    evidence("074", "lucid-dark", "wide", Screen::CheckIn);
}
#[test]
fn actions_checkin_lucid_dark_narrow() {
    evidence("074", "lucid-dark", "narrow", Screen::CheckIn);
}
#[test]
fn actions_checkin_lucid_light_wide() {
    evidence("074", "lucid-light", "wide", Screen::CheckIn);
}
#[test]
fn actions_checkin_lucid_light_narrow() {
    evidence("074", "lucid-light", "narrow", Screen::CheckIn);
}
#[test]
fn actions_more_lucid_dark_wide() {
    evidence("024", "lucid-dark", "wide", Screen::More);
}
#[test]
fn actions_more_lucid_dark_narrow() {
    evidence("024", "lucid-dark", "narrow", Screen::More);
}
#[test]
fn actions_more_lucid_light_wide() {
    evidence("024", "lucid-light", "wide", Screen::More);
}
#[test]
fn actions_more_lucid_light_narrow() {
    evidence("024", "lucid-light", "narrow", Screen::More);
}

#[test]
fn actions_card_chips_and_bars() {
    let h = harness("lucid-dark", WIDE, STATUS.to_owned());
    h.get_by_label("ctx 75%");
    h.get_by_label("probed");
    h.get_by_label("quiet 3m");
    h.get_by_label("Retry");
    assert_eq!(
        h.get_all_by_label("Respawn").count(),
        2,
        "error and stopped"
    );
    h.get_by_label("Stop command");
    h.get_by_label("Restart this agent");
    h.get_by_label("Full auto-mode is ON");
    h.get_by_label("Dismiss");
    h.get_by_label("Next that needs you (2)");
}

#[test]
fn actions_allow_session_deny_post_answers() {
    for (button, want) in [
        ("Allow", json!({"laneId": "lane-9", "allow": true})),
        (
            "Session",
            json!({"laneId": "lane-9", "allow": true, "scope": "session"}),
        ),
        ("\u{d7} Deny", json!({"laneId": "lane-9", "allow": false})),
    ] {
        let mut h = harness("lucid-dark", WIDE, one_lane("needs-approval", &json!([])));
        h.get_by_label(button).click();
        // Read before the next poll brings the engine's own state back.
        h.step();
        h.step();
        assert_eq!(posts(&h), [("/api/fleet/answer".to_owned(), want)]);
        assert!(
            h.query_by_label(button).is_none(),
            "optimistic: the bar goes"
        );
    }
}

#[test]
fn actions_auto_goes_through_the_risk_modal() {
    let mut h = harness("lucid-dark", WIDE, one_lane("awaiting-input", &json!([])));
    h.get_by_label("Full auto-mode").click();
    settle(&mut h);
    h.get_by_label("Enable full auto-mode?");
    assert_eq!(
        posts(&h),
        Vec::<(String, Json)>::new(),
        "turning on never posts before Accept"
    );
    h.key_press(Key::Escape);
    h.run();
    assert!(
        h.query_by_label("Enable full auto-mode?").is_none(),
        "Esc cancels"
    );
    assert_eq!(posts(&h), Vec::<(String, Json)>::new());
    h.get_by_label("Full auto-mode").click();
    settle(&mut h);
    h.get_by_label("Apply to all agents, including new ones")
        .click();
    h.run();
    h.get_by_label("Accept risk and enable").click();
    h.step();
    h.step();
    assert_eq!(
        posts(&h),
        [(
            "/api/fleet/auto".to_owned(),
            json!({"on": true, "acceptRisk": true})
        )]
    );
    h.get_by_label("Full auto-mode is ON");
}

#[test]
fn actions_send_on_idle_stages_on_busy() {
    let mut h = harness("lucid-dark", WIDE, one_lane("awaiting-input", &json!([])));
    h.get_by_label("Prompt this agent").focus();
    h.run();
    h.get_by_label("Prompt this agent").type_text("hello");
    h.run();
    h.get_by_label("Send to this agent").click();
    h.run();
    let p = posts(&h);
    assert_eq!(p[0].0, "/api/fleet/prompt");
    assert_eq!(
        (p[0].1["laneId"].as_str(), p[0].1["text"].as_str()),
        (Some("lane-9"), Some("hello"))
    );
    assert_eq!(p[0].1["stageId"].as_str().map(str::len), Some(32));

    let mut h = harness("lucid-dark", WIDE, one_lane("working", &json!([])));
    h.get_by_label("Prompt this agent").focus();
    h.run();
    h.get_by_label("Prompt this agent").type_text("later");
    h.run();
    h.get_by_label("Send to this agent").click();
    h.run();
    let p = posts(&h);
    assert_eq!(p[0].0, "/api/fleet/queue");
    assert_eq!(p[0].1["text"], "later");
    // The poll that answers the send may still move the bar.
    h.run_steps(2);
    h.get_by_label("\u{d7} Cancel").click();
    h.run();
    assert_eq!(
        posts(&h)[1],
        ("/api/fleet/cancel".to_owned(), json!({"laneId": "lane-9"}))
    );
}

#[test]
fn actions_stop_then_dismiss() {
    let mut h = harness("lucid-dark", WIDE, one_lane("working", &json!([])));
    h.get_by_label("Stop the agent. The card stays so you can read it, and Respawn revives it in place. Click again once stopped to dismiss it.").click();
    h.run();
    assert_eq!(
        posts(&h),
        [("/api/fleet/stop".to_owned(), json!({"laneId": "lane-9"}))]
    );
    // The poll is the truth: the engine now reports the lane stopped.
    h.state_mut().engine.status = one_lane("stopped", &json!([]));
    h.run_steps(12);
    h.get_by_label("Dismiss").click();
    h.run();
    assert_eq!(
        posts(&h)[1],
        ("/api/fleet/remove".to_owned(), json!({"laneId": "lane-9"}))
    );
}

#[test]
fn actions_recovery_and_drain() {
    let mut h = harness("lucid-dark", WIDE, one_lane("error", &json!([])));
    h.get_by_label("Retry").click();
    h.run();
    assert_eq!(
        posts(&h),
        [("/api/fleet/retry".to_owned(), json!({"laneId": "lane-9"}))]
    );

    // An idle lane with a staged prompt runs it, once.
    let h = harness(
        "lucid-dark",
        WIDE,
        one_lane("done", &json!([{"text": "next", "images": 2}])),
    );
    assert_eq!(
        posts(&h),
        [("/api/fleet/drain".to_owned(), json!({"laneId": "lane-9"}))]
    );
    h.get_by_label_contains("next [2 images]");
}

#[test]
fn actions_note_leaves_after_six_seconds() {
    let mut h = harness("lucid-dark", WIDE, one_lane("error", &json!([])));
    h.state_mut().engine.refuse = Some("/api/fleet/respawn");
    h.get_by_label("Respawn").click();
    h.run();
    h.get_by_label("the lane is held elsewhere");
    // 0.25 s a step: 7.5 s later the note is gone, as `setLaneNote` removes it after 6 s.
    h.run_steps(30);
    assert!(h.query_by_label("the lane is held elsewhere").is_none());
}

#[test]
fn actions_status_ask_is_ready_again_on_reopen() {
    let mut h = harness("lucid-dark", WIDE, one_lane("working", &json!([])));
    h.get_by_label("Check in").click();
    h.run();
    h.get_by_label("Ask for status").click();
    h.run();
    h.get_by_label("Sent - answers at the next tool boundary");
    h.get_by_label("Close").click();
    h.run();
    h.get_by_label("Check in").click();
    h.run();
    h.get_by_label("Ask for status");
}

/// Update loads a staged image-only prompt into the composer; `send` then sends it.
fn image_only_prompt_sends(send: fn(&mut Harness<'static, State>)) {
    let q = json!([{"text": "", "images": 1}]);
    let mut h = harness("lucid-dark", WIDE, one_lane("working", &q));
    h.get_by_label("Update staged prompt 1").click();
    // The engine took the item off its queue, so later polls list none. A fake that kept
    // listing it put the staged strip back mid-click and moved Send out from under the pointer.
    h.state_mut().engine.status = one_lane("working", &json!([]));
    h.run_steps(4);
    h.get_by_label("Remove pasted image 1");
    send(&mut h);
    h.run_steps(4);
    let (path, body) = posts(&h).pop().expect("a post");
    assert_eq!(path, "/api/fleet/queue", "a busy lane stages");
    assert_eq!(body["text"], "", "no text");
    assert_eq!(
        body["images"][0]["mimeType"], "image/png",
        "the image rides"
    );
}

#[test]
fn actions_image_only_prompt_sends_on_click() {
    image_only_prompt_sends(|h| h.get_by_label("Send to this agent").click());
}

#[test]
fn actions_image_only_prompt_sends_on_enter() {
    image_only_prompt_sends(|h| h.key_press(Key::Enter));
}

fn posted(h: &Harness<'_, State>, path: &str) -> usize {
    posts(h).iter().filter(|(p, _)| p == path).count()
}

#[test]
fn actions_enter_on_a_replaced_bar_answers_nothing() {
    // Respawn focused, then the lane asks for approval: one Enter must not grant it.
    let mut h = harness("lucid-dark", WIDE, one_lane("error", &json!([])));
    h.get_by_label("Respawn").focus();
    h.run();
    h.state_mut().engine.status = one_lane("needs-approval", &json!([]));
    h.run_steps(12);
    h.get_by_label("Session");
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert_eq!(posted(&h, "/api/fleet/answer"), 0, "{:?}", posts(&h));

    // Allow focused on one request, then another replaces it: Enter answers neither.
    h.get_by_label("Allow").focus();
    h.run();
    h.state_mut().engine.status =
        one_lane("needs-approval", &json!([])).replace("Run: ls", "Run: rm -rf build");
    h.run_steps(12);
    h.get_by_label("Run: rm -rf build");
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert_eq!(posted(&h, "/api/fleet/answer"), 0, "{:?}", posts(&h));
}

#[test]
fn actions_queue_holds_while_a_push_runs() {
    let q = json!([{"text": "a", "images": 0}]);
    let mut h = harness("lucid-dark", WIDE, one_lane("working", &q));
    h.state_mut().engine.hold = Some("/api/fleet/spawn");
    h.get_by_label("Push staged prompt 1 to a new parallel agent on its own worktree")
        .click();
    h.run_steps(2);
    assert_eq!(posted(&h, "/api/fleet/spawn"), 1, "{:?}", posts(&h));
    // The source goes idle with the pushed prompt still staged: it must not run it too.
    h.state_mut().engine.status = one_lane("done", &q);
    h.run_steps(12);
    assert_eq!(posted(&h, "/api/fleet/drain"), 0, "{:?}", posts(&h));
}

#[test]
fn actions_strip_click_lands_before_a_drain() {
    let q = json!([{"text": "a", "images": 0}, {"text": "b", "images": 0}]);
    let polls = |h: &Harness<'_, State>| *h.state().engine.polls.lock().expect("lock");
    let drained = |h: &Harness<'_, State>| posts(h).iter().any(|(x, _)| x == "/api/fleet/drain");
    // The release that clicks Remove and the poll that finds the lane idle must be able to land
    // in the same frame. Multi-pass layout makes the poll's frame hard to predict, so press and
    // release by hand, one frame each, sweeping the press across a whole poll period.
    let mut raced = 0;
    for wait in 0..12 {
        let mut h = harness("lucid-dark", WIDE, one_lane("working", &q));
        let start = polls(&h);
        while polls(&h) == start {
            h.step();
        }
        h.run_steps(wait);
        h.state_mut().engine.status = one_lane("done", &q);
        let pos = h.get_by_label("Remove staged prompt 1").rect().center();
        h.hover_at(pos);
        h.step();
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        h.event(button(true));
        h.step();
        if drained(&h) {
            // The poll came before the release: draining then is right.
            continue;
        }
        let before = polls(&h);
        h.event(button(false));
        h.step();
        raced += usize::from(polls(&h) > before);
        assert!(
            !drained(&h),
            "wait {wait}: drained with a click pending: {:?}",
            posts(&h)
        );
        h.run_steps(4);
        let p = posts(&h);
        let remove = p.iter().position(|(x, _)| x == "/api/fleet/queue/remove");
        let drain = p.iter().position(|(x, _)| x == "/api/fleet/drain");
        assert!(remove.is_some(), "wait {wait}: {p:?}");
        assert!(
            drain.is_none_or(|d| remove < Some(d)),
            "wait {wait}, remove first: {p:?}"
        );
    }
    assert!(raced > 0, "no release shared a frame with a poll");
}

#[test]
fn actions_push_uses_the_model_just_picked() {
    let mut st: Json =
        serde_json::from_str(&one_lane("working", &json!([{"text": "a", "images": 0}])))
            .expect("json");
    let mut other = st["data"]["lanes"][0].clone();
    other["id"] = json!("lane-8");
    other["name"] = json!("other");
    other["model"] = json!("m2");
    other["queued"] = json!([]);
    st["data"]["lanes"]
        .as_array_mut()
        .expect("lanes")
        .push(other);
    let mut h = harness("lucid-dark", WIDE, st.to_string());
    h.get_all_by_label("Agent model")
        .next()
        .expect("picker")
        .click();
    h.run();
    h.get_all_by_label("m2").last().expect("option").click();
    h.run();
    assert_eq!(
        posts(&h)[0],
        (
            "/api/fleet/model".to_owned(),
            json!({"laneId": "lane-9", "model": "m2"})
        )
    );
    h.get_by_label("Push staged prompt 1 to a new parallel agent on its own worktree")
        .click();
    h.run_steps(2);
    let spawn = posts(&h)
        .into_iter()
        .find(|(p, _)| p == "/api/fleet/spawn")
        .expect("spawn");
    assert_eq!(spawn.1["model"], "m2");
}

const DIRECT: &str = "openai/gpt-6";
const GOV: &str = "asksage-openai/gpt-6";

/// Three working lanes, on a direct model, on [`DIRECT`] and on [`GOV`], with the first card's
/// model box open. Returns how many more times [`DIRECT`] and [`GOV`] show than before it opened.
fn open_first_model_box(
    asksage: Option<&'static str>,
) -> (Harness<'static, State>, [Option<usize>; 2]) {
    let mut st: Json = serde_json::from_str(&one_lane("working", &json!([]))).expect("json");
    let base = st["data"]["lanes"][0].clone();
    let lanes: Vec<Json> = ["anthropic/claude-opus-5-5", DIRECT, GOV]
        .iter()
        .enumerate()
        .map(|(i, model)| {
            let mut lane = base.clone();
            lane["id"] = json!(format!("lane-{i}"));
            lane["name"] = json!(format!("agent {i}"));
            lane["model"] = json!(model);
            lane
        })
        .collect();
    st["data"]["lanes"] = json!(lanes);
    let mut h = harness_with("lucid-dark", WIDE, st.to_string(), asksage);
    let count = |h: &Harness<'_, State>| [DIRECT, GOV].map(|m| h.query_all_by_label(m).count());
    let before = count(&h);
    h.get_all_by_label("Agent model")
        .next()
        .expect("picker")
        .click();
    h.run();
    let after = count(&h);
    let more = [0, 1].map(|i| after[i].checked_sub(before[i]));
    (h, more)
}

#[test]
fn actions_lockdown_card_offers_and_posts_only_allowed_models() {
    let (_, more) = open_first_model_box(Some(ASKSAGE_OFF));
    assert_eq!(more, [Some(1), Some(1)], "lockdown off offers both");

    let (mut h, more) = open_first_model_box(Some(ASKSAGE_ONLY));
    assert_eq!(more, [Some(0), Some(1)], "lockdown hides the direct model");
    h.get_all_by_label(GOV).last().expect("option").click();
    h.run();
    assert_eq!(
        posts(&h),
        [(
            "/api/fleet/model".to_owned(),
            json!({"laneId": "lane-0", "model": GOV})
        )]
    );
}

#[test]
fn actions_card_offers_no_other_model_while_lockdown_is_unknown() {
    let (h, more) = open_first_model_box(None);
    assert_eq!(more, [Some(0), Some(0)]);
    assert_eq!(posts(&h), Vec::<(String, Json)>::new());
}

#[test]
fn actions_more_menu_and_next() {
    let mut h = harness("lucid-dark", WIDE, STATUS.to_owned());
    h.get_by_label("More").click();
    h.run();
    h.get_by_label("Grid of four").click();
    h.run();
    assert_eq!(
        posts(&h),
        [(
            "/api/fleet/boards/layout".to_owned(),
            json!({"id": "all", "layout": "grid4"})
        )]
    );
    h.get_by_label("Next that needs you (2)").click();
    // The card it brings up scrolls into view, which takes a few frames.
    h.run_steps(10);
    assert_eq!(h.get_all_by_label("Check in").count(), 6);
}

/// Stop turns into Dismiss in place, and Dismiss takes the card out of the grid.
#[test]
fn a_second_press_on_stop_is_not_a_dismiss() {
    let mut h = harness("lucid-dark", WIDE, one_lane("working", &json!([])));
    let stop = "Stop the agent. The card stays so you can read it, and Respawn revives it in place. Click again once stopped to dismiss it.";
    double_press::one_each(&mut h, stop, |h| posts(h).len());
}

/// Two images an Update brought back: the strip closes up when one is taken off.
#[test]
fn a_second_press_takes_no_second_pasted_image() {
    let q = json!([{"text": "", "images": 1}]);
    let mut h = harness("lucid-dark", WIDE, one_lane("working", &q));
    h.get_by_label("Update staged prompt 1").click();
    h.state_mut().engine.status = one_lane("working", &json!([]));
    h.run_steps(4);
    double_press::one_each(&mut h, "Remove pasted image 1", |h| {
        2 - usize::from(h.query_by_label("Remove pasted image 1").is_some())
            - usize::from(h.query_by_label("Remove pasted image 2").is_some())
    });
}
