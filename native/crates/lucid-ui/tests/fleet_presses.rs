// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Fleet cards under quick presses and late or refused answers: what a second press hits, where a prompt
//! goes that the engine did not take, and what a request and the full auto-mode dialog show.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, EngineStream, MemPrefs, Method,
    Requests, StreamCall, StreamSink, fleet,
};
use lucid_ui_kit::theme;
use serde_json::{Value, json};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const BOX: &str = "Prompt this agent";
const SEND: &str = "Send to this agent";
const STOP: &str = "Stop the agent.";
const BOLT: &str = "Full auto-mode";
const BOLT_ON: &str = "Full auto-mode is ON";
const RISK: &str = "Enable full auto-mode?";
const ACCEPT: &str = "Accept risk and enable";

type Reply = Result<String, EngineError>;

#[derive(Default)]
struct World {
    answers: BTreeMap<String, Reply>,
    hold: Vec<String>,
    held: Vec<(String, Reply, EngineReply)>,
    posts: Vec<(String, Value)>,
    watches: Vec<StreamSink>,
}

/// Answers from a table; a held path answers later, with what the table said when it was asked.
#[derive(Default, Clone)]
struct Fake(Arc<Mutex<World>>);

impl std::fmt::Debug for Fake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Fake")
    }
}

impl Fake {
    fn world(&self) -> MutexGuard<'_, World> {
        self.0.lock().expect("lock")
    }

    fn set(&self, path: &str, data: &Value) {
        let body = json!({ "ok": true, "data": data }).to_string();
        self.answer(path, Ok(body));
    }

    fn answer(&self, path: &str, reply: Reply) {
        self.world().answers.insert(path.to_owned(), reply);
    }

    fn lanes(&self, lanes: &[Value]) {
        self.set(
            "/api/fleet/status",
            &json!({"lanes": lanes, "resources": {"cpuPct": 10, "memPct": 10, "pressurePct": 90,
                "sustainMs": 30000, "cpuHotMs": 0, "memHotMs": 0}}),
        );
    }

    fn hold(&self, path: &str) {
        self.world().hold.push(path.to_owned());
    }

    /// Answers the held calls of `path`; later ones answer at once.
    fn release(&self, path: &str) {
        self.world().hold.retain(|p| p != path);
        let held = std::mem::take(&mut self.world().held);
        let (now, later) = held.into_iter().partition(|h| h.0 == path);
        self.world().held = later;
        for (_, was, reply) in now {
            reply(was);
        }
    }

    /// What a lane's watch says when its agent asks for something: the status is read again.
    fn wake(&self) {
        for sink in &self.world().watches {
            sink.line(r#"{"type":"permission"}"#.into());
        }
    }

    fn posts(&self, path: &str) -> Vec<Value> {
        let world = self.world();
        let of = world.posts.iter().filter(|(p, _)| p == path);
        of.map(|(_, body)| body.clone()).collect()
    }
}

impl Engine for Fake {
    fn call(&self, c: EngineCall, reply: EngineReply) {
        let path = c.path.split('?').next().unwrap_or_default().to_owned();
        let mut world = self.world();
        if c.method == Method::Post {
            let body = c.body.and_then(|b| serde_json::from_str(&b).ok());
            world.posts.push((path.clone(), body.unwrap_or_default()));
        }
        let answer = match world.answers.get(&path) {
            Some(a) => a.clone(),
            None if c.method == Method::Post => Ok(r#"{"ok":true,"data":{"ok":true}}"#.into()),
            None => Err(EngineError::Failed("no route".into())),
        };
        if world.hold.contains(&path) {
            world.held.push((path, answer, reply));
            return;
        }
        drop(world);
        reply(answer);
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, _: StreamCall) -> EngineStream {
        let (stream, sink) = EngineStream::new();
        self.world().watches.push(sink);
        stream
    }
}

fn lane(id: &str, name: &str, status: &str) -> Value {
    json!({"id": id, "name": name, "cwd": format!("/w/{name}"), "model": "m1", "status": status,
        "lastActivityAt": 1_766_300_400_000_i64, "turns": 1, "canRetry": true, "respawns": 0,
        "autoApprove": false, "queued": [], "openCalls": 0})
}

fn asking(id: &str, name: &str, what: &str) -> Value {
    let mut l = lane(id, name, "needs-approval");
    l["pendingApproval"] = json!({"summary": what, "kind": "bash"});
    l
}

fn fake(lanes: &[Value]) -> Fake {
    let f = Fake::default();
    f.lanes(lanes);
    f.set(
        "/api/fleet/boards",
        &json!({"v": 1, "next": 1, "boards": [], "everything": {"layout": "side"}}),
    );
    f.set("/api/fleet/transcript", &json!({"turns": []}));
    f.answer("/api/fleet/prompt", Ok("{\"type\":\"done\"}\n".into()));
    f
}

struct State {
    area: Box<dyn Area>,
    engine: Fake,
    prefs: MemPrefs,
    toasts: Vec<String>,
}

type H = Harness<'static, State>;

fn fleet_at(f: &Fake, size: Vec2, scale: f32) -> H {
    let state = State {
        area: fleet::area_at(|| 1_766_300_430_000.0),
        engine: f.clone(),
        prefs: MemPrefs::default(),
        toasts: Vec::new(),
    };
    let mut h = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(scale)
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, s: &mut State| {
                if !lucid_ui_kit::look::enabled(ui.ctx()) {
                    lucid_ui_kit::look::enable(ui.ctx());
                    theme::apply(ui.ctx(), theme::lucid_dark());
                    ui.ctx().request_repaint();
                    return;
                }
                let requests = Requests::default();
                let ctx =
                    AreaCtx::new(theme::lucid_dark(), &requests, &s.engine).with_prefs(&s.prefs);
                s.area.ui(ui, &ctx);
                let toasts = requests.take_toasts().into_iter();
                s.toasts
                    .extend(toasts.map(|t| format!("{} {}", t.title, t.desc)));
            },
            state,
        );
    // A request takes no press in its first moments.
    h.run_steps(40);
    h
}

fn fleet(f: &Fake) -> H {
    fleet_at(f, WIDE, 1.0)
}

/// One press and release at `pos`, then `rest` more frames.
fn click_at(h: &mut H, pos: Pos2, rest: usize) {
    h.hover_at(pos);
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    h.run_steps(rest);
}

fn first(h: &H, label: &str) -> Pos2 {
    let found = h.query_all_by_label_contains(label).next();
    found.expect(label).rect().center()
}

fn has(h: &H, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

fn says(h: &H, words: &str) -> bool {
    h.query_all_by_label_contains(words).next().is_some()
}

fn type_in(h: &mut H, text: &str) {
    h.get_by_label(BOX).focus();
    h.run_steps(2);
    h.get_by_label(BOX).type_text(text);
    h.run_steps(2);
}

fn field(h: &H) -> String {
    h.get_by_label(BOX).value().unwrap_or_default()
}

#[test]
fn a_second_press_on_send_does_not_cancel() {
    for gap in [1, 6, 14] {
        let f = fake(&[lane("a", "alpha", "done")]);
        f.hold("/api/fleet/prompt");
        let mut h = fleet(&f);
        type_in(&mut h, "one");
        let send = h.get_by_label(SEND).rect().center();
        click_at(&mut h, send, gap);
        click_at(&mut h, send, 2);
        assert_eq!(f.posts("/api/fleet/prompt").len(), 1);
        assert_eq!(f.posts("/api/fleet/cancel").len(), 0, "{gap} frames later");
        // Once it has been in view, it cancels.
        h.run_steps(60);
        h.get_by_label("\u{d7} Cancel").click();
        h.run_steps(2);
        assert_eq!(f.posts("/api/fleet/cancel").len(), 1);
    }
}

#[test]
fn quick_presses_on_the_x_stop_one_agent() {
    let f = fake(&[
        lane("a", "alpha", "working"),
        lane("b", "beta", "working"),
        lane("c", "gamma", "working"),
    ]);
    let mut h = fleet(&f);
    let x = first(&h, STOP);
    f.hold("/api/fleet/status");
    for _ in 0..5 {
        click_at(&mut h, x, 1);
    }
    assert_eq!(f.posts("/api/fleet/stop"), [json!({"laneId": "a"})]);
    assert_eq!(f.posts("/api/fleet/remove"), Vec::<Value>::new());
    // A press of its own dismisses the stopped card.
    h.run_steps(60);
    click_at(&mut h, x, 2);
    assert_eq!(f.posts("/api/fleet/remove"), [json!({"laneId": "a"})]);
}

#[test]
fn a_prompt_the_engine_did_not_take_returns_to_the_box() {
    let busy = "{\"type\":\"ping\"}\n{\"type\":\"error\",\"message\":\"agent is busy\"}\n";
    for (reply, why) in [
        (Err(EngineError::Failed("timed out".into())), "timed out"),
        (Ok(busy.to_owned()), "agent is busy"),
        (Ok(String::new()), "did not take the prompt"),
    ] {
        let f = fake(&[lane("a", "alpha", "awaiting-input")]);
        f.answer("/api/fleet/prompt", reply);
        f.hold("/api/fleet/prompt");
        let mut h = fleet(&f);
        type_in(&mut h, "a long careful prompt");
        h.key_press(Key::Enter);
        h.run_steps(4);
        assert_eq!(field(&h), "", "sent");
        type_in(&mut h, "and then");
        f.release("/api/fleet/prompt");
        h.run_steps(4);
        assert_eq!(field(&h), "a long careful prompt\nand then");
        assert!(says(&h, why), "{why}");
    }
    // A turn that began and then failed took its prompt.
    let f = fake(&[lane("a", "alpha", "awaiting-input")]);
    let late = "{\"type\":\"token\",\"text\":\"x\"}\n{\"type\":\"error\",\"message\":\"no\"}\n";
    f.answer("/api/fleet/prompt", Ok(late.into()));
    let mut h = fleet(&f);
    type_in(&mut h, "go");
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(field(&h), "");
}

#[test]
fn an_answered_request_stays_gone_when_an_older_status_lands() {
    let f = fake(&[asking("a", "alpha", "Run: ls")]);
    let mut h = fleet(&f);
    f.hold("/api/fleet/status");
    f.hold("/api/fleet/answer");
    h.run_steps(200);
    let allow = first(&h, "Allow");
    click_at(&mut h, allow, 2);
    f.release("/api/fleet/status");
    h.run_steps(4);
    assert!(!has(&h, "Run: ls"), "asked before the answer");
    // Asked again while the answer is still on its way.
    h.run_steps(200);
    assert!(!has(&h, "Run: ls"), "asked before the answer landed");
    f.lanes(&[asking("a", "alpha", "Run: cargo test")]);
    f.release("/api/fleet/answer");
    h.run_steps(200);
    assert!(has(&h, "Run: cargo test"), "the next one shows");
    assert_eq!(f.posts("/api/fleet/answer").len(), 1);
}

#[test]
fn a_second_press_does_not_answer_the_next_request() {
    for gap in [1, 6, 14] {
        let f = fake(&[asking("a", "alpha", "Run: ls")]);
        let mut h = fleet(&f);
        let allow = first(&h, "Allow");
        f.lanes(&[asking("a", "alpha", "Run: cargo test")]);
        click_at(&mut h, allow, 0);
        f.wake();
        h.run_steps(gap.max(4));
        assert!(has(&h, "Run: cargo test"));
        let allow = first(&h, "Allow");
        click_at(&mut h, allow, 2);
        assert_eq!(f.posts("/api/fleet/answer").len(), 1, "{gap} frames later");
        h.run_steps(60);
        click_at(&mut h, allow, 2);
        assert_eq!(f.posts("/api/fleet/answer").len(), 2, "in view long enough");
    }
}

fn asking_as(id: &str, ask: &str, what: &str) -> Value {
    let mut l = asking(id, "alpha", what);
    l["pendingApproval"]["id"] = json!(ask);
    l
}

/// What an engine with request ids says to an answer that named another request than the open one.
fn changed(ask: &str, what: &str) -> Value {
    json!({"ok": false, "changed": true, "pendingApproval": {"id": ask, "summary": what, "kind": "bash"}})
}

const CHANGED: &str = "The request has changed. The new one is shown.";

#[test]
fn an_answer_names_the_request_on_the_card() {
    for (button, want) in [
        (
            "Allow",
            json!({"laneId": "a", "askId": "r1", "allow": true}),
        ),
        (
            "Session",
            json!({"laneId": "a", "askId": "r1", "allow": true, "scope": "session"}),
        ),
        (
            "\u{d7} Deny",
            json!({"laneId": "a", "askId": "r1", "allow": false}),
        ),
    ] {
        let f = fake(&[asking_as("a", "r1", "Run: ls")]);
        let mut h = fleet(&f);
        let at = h.get_by_label(button).rect().center();
        click_at(&mut h, at, 2);
        assert_eq!(f.posts("/api/fleet/answer"), [want]);
    }
}

#[test]
fn a_refused_answer_shows_the_new_request_and_says_so() {
    let f = fake(&[asking_as("a", "r1", "Run: ls")]);
    f.set("/api/fleet/answer", &changed("r2", "Run: git push --force"));
    let mut h = fleet(&f);
    // A status asked before the answer lists the first request; it lands after the refusal.
    f.hold("/api/fleet/status");
    h.run_steps(200);
    let allow = first(&h, "Allow");
    click_at(&mut h, allow, 2);
    assert!(has(&h, "Run: git push --force"), "the refusal brings it");
    assert!(says(&h, CHANGED));
    f.lanes(&[asking_as("a", "r2", "Run: git push --force")]);
    f.release("/api/fleet/status");
    h.run_steps(8);
    assert!(has(&h, "Run: git push --force") && !has(&h, "Run: ls"));
    // A press meant for the first one answers nothing; one of its own names the new request.
    let allow = first(&h, "Allow");
    click_at(&mut h, allow, 2);
    assert_eq!(f.posts("/api/fleet/answer").len(), 1);
    f.set("/api/fleet/answer", &json!({"ok": true}));
    h.run_steps(60);
    click_at(&mut h, allow, 2);
    let posts = f.posts("/api/fleet/answer");
    let named: Vec<_> = posts.iter().map(|p| p["askId"].clone()).collect();
    assert_eq!(named, ["r1", "r2"]);
}

#[test]
fn an_allow_the_engine_takes_as_too_early_leaves_the_request_to_answer() {
    let f = fake(&[asking_as("a", "r1", "Run: ls")]);
    f.set("/api/fleet/answer", &changed("r1", "Run: ls"));
    let mut h = fleet(&f);
    h.run_steps(60);
    let allow = first(&h, "Allow");
    click_at(&mut h, allow, 4);
    assert!(has(&h, "Run: ls") && says(&h, CHANGED));
    f.set("/api/fleet/answer", &json!({"ok": true}));
    h.run_steps(60);
    click_at(&mut h, allow, 2);
    let posts = f.posts("/api/fleet/answer");
    let named: Vec<_> = posts.iter().map(|p| p["askId"].clone()).collect();
    assert_eq!(named, ["r1", "r1"]);
}

#[test]
fn enter_held_over_a_changed_request_answers_once() {
    // The engine gives the next request, or the same one back.
    for next in ["r2", "r1"] {
        let f = fake(&[asking_as("a", "r1", "Run: ls")]);
        f.set("/api/fleet/answer", &changed(next, "Run: git push --force"));
        let mut h = fleet(&f);
        h.run_steps(60);
        h.get_by_label("Allow").focus();
        h.run_steps(2);
        h.key_down(Key::Enter);
        h.run_steps(4);
        assert_eq!(f.posts("/api/fleet/answer").len(), 1, "{next}: the press");
        assert!(says(&h, CHANGED), "{next}");
        f.lanes(&[asking_as("a", next, "Run: git push --force")]);
        // The key stays down and repeats, as a keyboard does, for two seconds. The focus is asked back
        // each time: a repeat alone presses a button that has it.
        for _ in 0..60 {
            h.get_by_label("Allow").focus();
            h.event(Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: true,
                modifiers: Modifiers::NONE,
            });
            h.run_steps(2);
        }
        assert_eq!(f.posts("/api/fleet/answer").len(), 1, "{next}: held");
        assert!(has(&h, "Run: git push --force"), "{next}: still asked");
        // Let go, and a new press answers the request shown.
        h.key_up(Key::Enter);
        h.run_steps(4);
        h.get_by_label("Allow").focus();
        h.run_steps(2);
        h.key_press(Key::Enter);
        h.run_steps(2);
        let posts = f.posts("/api/fleet/answer");
        let named: Vec<_> = posts.iter().map(|p| p["askId"].clone()).collect();
        assert_eq!(named, ["r1", next], "a new press");
    }
}

#[test]
fn the_next_request_with_the_same_words_is_a_new_one() {
    let f = fake(&[asking_as("a", "r1", "Run: ls")]);
    let mut h = fleet(&f);
    h.get_by_label("Allow").focus();
    h.run_steps(2);
    f.lanes(&[asking_as("a", "r2", "Run: ls")]);
    h.run_steps(200);
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert_eq!(f.posts("/api/fleet/answer"), Vec::<Value>::new());
    let allow = first(&h, "Allow");
    click_at(&mut h, allow, 2);
    assert_eq!(f.posts("/api/fleet/answer")[0]["askId"], "r2");
}

#[test]
fn full_auto_stays_on_when_the_engine_does_not_turn_it_off() {
    let mut a = lane("a", "alpha", "done");
    a["autoApprove"] = json!(true);
    let f = fake(&[a]);
    let mut h = fleet(&f);
    f.hold("/api/fleet/status");
    let refused = json!({"ok": false, "reason": "unknown agent"});
    f.set("/api/fleet/auto", &refused);
    h.get_by_label(BOLT_ON).click();
    h.run_steps(4);
    assert!(has(&h, BOLT_ON));
    assert!(says(&h, "still on: unknown agent"));

    let failed = Err(EngineError::Failed("timed out".into()));
    f.answer("/api/fleet/auto", failed);
    h.get_by_label(BOLT_ON).click();
    h.run_steps(4);
    assert!(has(&h, BOLT_ON));
    assert!(says(&h, "still on:"));
}

#[test]
fn the_full_auto_dialog_names_its_agent_and_says_a_refusal() {
    let f = fake(&[lane("a", "alpha", "done"), lane("b", "beta", "done")]);
    let mut h = fleet(&f);
    let bolt = first(&h, BOLT);
    click_at(&mut h, bolt, 40);
    assert!(has(&h, "Agent: alpha"));
    f.set(
        "/api/fleet/auto",
        &json!({"ok": false, "reason": "turned off by policy"}),
    );
    h.get_by_label(ACCEPT).click();
    h.run_steps(4);
    assert!(has(&h, RISK), "it stays open");
    assert!(says(&h, "turned off by policy"));
    assert!(!has(&h, BOLT_ON));

    f.set("/api/fleet/auto", &json!({"ok": true}));
    // The refusal moved the buttons.
    h.run_steps(40);
    h.get_by_label(ACCEPT).click();
    h.run_steps(4);
    assert!(!has(&h, RISK));
    assert!(has(&h, BOLT_ON));
}

#[test]
fn the_full_auto_dialog_closes_when_its_agent_is_gone() {
    let f = fake(&[lane("a", "alpha", "done"), lane("b", "beta", "done")]);
    let mut h = fleet(&f);
    let bolt = first(&h, BOLT);
    click_at(&mut h, bolt, 40);
    assert!(has(&h, RISK));
    f.lanes(&[lane("b", "beta", "done")]);
    h.run_steps(200);
    assert!(!has(&h, RISK));
}

#[test]
fn the_full_auto_dialog_keeps_its_buttons_in_view() {
    // The smallest window, at 100% and at 150% zoom, with and without a refusal under the box.
    for scale in [1.0, 1.5] {
        let size = Vec2::new(870.0, 556.0) / scale;
        let f = fake(&[lane("a", "alpha", "done")]);
        f.set(
            "/api/fleet/auto",
            &json!({"ok": false, "reason": "turned off by policy"}),
        );
        let mut h = fleet_at(&f, size, scale);
        h.get_by_label(BOLT).scroll_to_me();
        h.run_steps(4);
        h.get_by_label(BOLT).click();
        h.run_steps(40);
        for round in 0..2 {
            // The dialog reaches at most 86% of the height, around the middle.
            let margin = size.y * 0.07;
            let seen = Rect::from_min_size(Pos2::ZERO, size).shrink2(Vec2::new(0.0, margin));
            for label in ["Cancel", ACCEPT] {
                let r = h.get_by_label(label).rect();
                assert!(seen.contains_rect(r), "{label} {r:?} at {scale}, {round}");
            }
            let accept = h.get_by_label(ACCEPT).rect().center();
            click_at(&mut h, accept, 6);
            assert!(says(&h, "turned off by policy"), "the button is reached");
        }
    }
}

#[test]
fn a_long_request_is_read_in_full_with_the_keyboard() {
    let long = format!("Run: {}; echo the end", "cargo test && ".repeat(200));
    let f = fake(&[asking("a", "alpha", &long)]);
    let mut h = fleet_at(&f, Vec2::new(870.0, 556.0), 1.0);
    let focused = |h: &H| {
        #[expect(
            clippy::redundant_closure_for_method_calls,
            reason = "the method itself is not general enough over the node's lifetime"
        )]
        let node = h.query_all_by(|n| n.is_focused()).next();
        node.and_then(|n| n.accesskit_node().label())
            .unwrap_or_default()
    };
    let mut before = Vec::new();
    while focused(&h) != long {
        assert!(before.len() < 60, "never reached: {before:?}");
        h.key_press(Key::Tab);
        h.run_steps(2);
        before.push(focused(&h));
    }
    assert!(!before.iter().any(|l| l == "Allow"), "it comes first");
    h.key_press(Key::Enter);
    h.run_steps(4);
    let reader = "The whole request";
    assert_eq!(focused(&h), reader);
    let text = h.get_by_label(reader).value().unwrap_or_default();
    assert!(text.starts_with(&long), "{text}");
    // The arrows move through it, and it cannot be changed.
    let top = h.get_by_label(reader).rect().top();
    for _ in 0..40 {
        h.key_press(Key::ArrowDown);
        h.run_steps(2);
    }
    assert!(h.get_by_label(reader).rect().top() < top, "it scrolls");
    h.get_by_label(reader).type_text("x");
    h.run_steps(2);
    assert_eq!(h.get_by_label(reader).value().unwrap_or_default(), text);
    assert_eq!(f.posts("/api/fleet/answer"), Vec::<Value>::new());

    // A short one is a plain line.
    let f = fake(&[asking("a", "alpha", "Run: ls")]);
    let h = fleet(&f);
    let short = h.get_by_label("Run: ls");
    assert_eq!(short.accesskit_node().role(), egui::accesskit::Role::Label);
}

/// When the agents on the grid change, the cards move: an Allow under the pointer that belongs to another agent
/// takes no press at first.
#[test]
fn an_allow_that_moved_takes_no_press_at_first() {
    let four = || -> Vec<Value> {
        (0..4)
            .map(|i| asking(&format!("l{i}"), &format!("agent{i}"), &format!("Run: {i}")))
            .collect()
    };
    let gone = four().split_off(1);
    let mut joined = four();
    joined.insert(0, lane("new", "newcomer", "working"));
    for after in [gone, joined] {
        let f = fake(&four());
        let mut h = fleet(&f);
        let places =
            |h: &H| -> Vec<Rect> { h.query_all_by_label("Allow").map(|n| n.rect()).collect() };
        let before = places(&h);
        f.lanes(&after);
        f.wake();
        for _ in 0..400 {
            if places(&h) != before {
                break;
            }
            h.step();
        }
        let now = places(&h);
        let other = before.iter().enumerate().find(|(i, b)| {
            now.iter()
                .enumerate()
                .any(|(j, a)| (now.len() < before.len() || *i != j) && a.contains(b.center()))
        });
        let at = other
            .expect("another agent's Allow stands there")
            .1
            .center();
        click_at(&mut h, at, 2);
        assert_eq!(f.posts("/api/fleet/answer"), [Value::Null; 0]);
        h.run_steps(60);
        click_at(&mut h, at, 2);
        assert_eq!(f.posts("/api/fleet/answer").len(), 1);
    }
}

/// However slow the presses at one place are, they close one agent.
#[test]
fn presses_that_go_on_at_one_x_close_one_agent() {
    for gap in [1, 10, 21, 36, 60, 90] {
        let lanes = ["a", "b", "c"].map(|id| lane(id, id, "working"));
        let f = fake(&lanes);
        let mut h = fleet(&f);
        let x = first(&h, STOP);
        f.hold("/api/fleet/status");
        for _ in 0..5 {
            click_at(&mut h, x, gap);
        }
        let ids: Vec<Value> = ["/api/fleet/stop", "/api/fleet/remove"]
            .iter()
            .flat_map(|p| f.posts(p))
            .map(|b| b["laneId"].clone())
            .collect();
        assert!(
            !ids.is_empty() && ids.iter().all(|id| id == "a"),
            "{gap}: {ids:?}"
        );
        // The pointer went elsewhere and came back.
        h.hover_at(x + Vec2::new(60.0, 60.0));
        h.run_steps(60);
        let stops = f.posts("/api/fleet/stop").len();
        if f.posts("/api/fleet/remove").len() == 1 {
            click_at(&mut h, x, 2);
            assert_eq!(f.posts("/api/fleet/stop").len(), stops + 1, "{gap}");
        }
    }
}

fn models(names: &[&str]) -> Value {
    let options: Vec<Value> = names
        .iter()
        .map(|n| json!({"value": format!("openai/{n}"), "name": n.to_uppercase()}))
        .collect();
    json!([{"id": "model", "currentValue": "openai/m1", "options": options}])
}

/// Lockdown off, one provider connected and these models.
fn with_models(f: &Fake, names: &[&str]) {
    f.set("/api/config", &models(names));
    f.set("/api/asksage", &json!({"configured": false, "only": false}));
    f.set(
        "/api/managed",
        &json!({"managed": false, "asksageOnly": false}),
    );
    f.set("/api/local-providers", &json!({"providers": []}));
    f.set(
        "/api/auth",
        &json!({"gateway": [], "others": [], "majors": []}),
    );
    f.set("/api/workspace", &json!({"current": "/w/x"}));
    f.set("/api/vault/list", &json!({"status": {"state": "ok"}}));
}

#[test]
fn a_card_offers_every_model_and_says_a_refused_change() {
    let mut a = lane("a", "alpha", "done");
    a["model"] = json!("openai/m1");
    let f = fake(&[a]);
    with_models(&f, &["m1", "m2", "m3"]);
    f.set(
        "/api/fleet/model",
        &json!({"ok": false, "reason": "a turn runs"}),
    );
    let mut h = fleet(&f);
    h.get_by_label("Agent model").click();
    h.run_steps(4);
    for name in ["M1", "M2", "M3"] {
        assert!(has(&h, name), "{name}");
    }
    h.get_by_label("M3").click();
    h.run_steps(4);
    assert_eq!(
        f.posts("/api/fleet/model"),
        [json!({"laneId": "a", "model": "openai/m3"})]
    );
    assert!(says(&h, "The model was not changed: a turn runs."));
}

#[test]
fn a_draft_stays_while_the_engine_brings_its_agents_back() {
    let both = [lane("a", "alpha", "done"), lane("b", "beta", "done")];
    let f = fake(&both[..1]);
    let mut h = fleet(&f);
    type_in(&mut h, "half written");
    f.set(
        "/api/fleet/status",
        &json!({"lanes": [both[1]], "restoring": true, "resources": {"cpuPct": 10, "memPct": 10,
            "pressurePct": 90, "sustainMs": 30000, "cpuHotMs": 0, "memHotMs": 0}}),
    );
    h.run_steps(200);
    assert_eq!(field(&h), "", "only the other one is here");
    f.lanes(&both[..1]);
    h.run_steps(200);
    assert_eq!(field(&h), "half written");
}

#[test]
fn an_agent_that_was_not_removed_stays_and_says_so() {
    let f = fake(&[lane("a", "alpha", "stopped")]);
    let gone = Err(EngineError::Failed("timed out".into()));
    f.answer("/api/fleet/remove", gone);
    let mut h = fleet(&f);
    h.get_by_label("Dismiss").click();
    h.run_steps(4);
    assert!(says(&h, "alpha"));
    assert!(says(&h, "This agent was not removed"));
}

#[test]
fn a_spawn_refused_after_its_form_closed_is_told() {
    let f = fake(&[lane("a", "alpha", "done")]);
    with_models(&f, &["m1"]);
    f.set(
        "/api/fleet/spawn",
        &json!({"ok": false, "reason": "no such folder"}),
    );
    f.hold("/api/fleet/spawn");
    let mut h = fleet(&f);
    h.get_by_label("+ Agent").click();
    h.run_steps(8);
    h.get_by_label("Spawn").click();
    h.run_steps(4);
    h.get_by_label("Close the new-agent form").click();
    h.run_steps(4);
    assert_eq!(h.state().toasts, [""; 0]);
    f.release("/api/fleet/spawn");
    h.run_steps(4);
    assert_eq!(
        h.state().toasts,
        ["The agent was not started no such folder"]
    );
}

#[test]
fn escape_leaves_the_prompt_field_before_it_minimizes() {
    let f = fake(&[lane("a", "alpha", "done")]);
    let mut h = fleet(&f);
    type_in(&mut h, "x");
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(has(&h, BOX), "the panel stays");
    assert!(!h.get_by_label(BOX).is_focused());
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(!has(&h, BOX), "minimized");
}

#[test]
fn a_screen_reader_hears_whose_buttons_they_are() {
    let f = fake(&[
        asking("a", "alpha", "Run: a"),
        asking("b", "beta", "Run: b"),
    ]);
    let mut h = fleet(&f);
    for name in ["Agent alpha", "Agent beta"] {
        let card = h.get_by_role_and_label(egui::accesskit::Role::Group, name);
        assert_eq!(card.query_all_by_label("Allow").count(), 1, "{name}");
    }
    // Every Tab stop has a name.
    for _ in 0..40 {
        h.key_press(Key::Tab);
        h.run_steps(2);
        #[expect(
            clippy::redundant_closure_for_method_calls,
            reason = "the method itself is not general enough over the node's lifetime"
        )]
        let on = h.query_all_by(|n| n.is_focused()).next();
        if let Some(n) = on {
            let n = n.accesskit_node();
            assert!(n.label().or_else(|| n.value()).is_some(), "{n:?}");
        }
    }
}
