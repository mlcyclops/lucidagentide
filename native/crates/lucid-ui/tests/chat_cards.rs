// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The cards of a failed or held turn: switch and retry, the usage-limit offer, the network
//! stand-by and the offline hold. Real clicks and keys against a scripted engine; the point of
//! most tests is that a prompt goes out exactly as often as it should.

mod chat_fake;

use std::collections::VecDeque;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chat_fake::stream_over;
use egui::accesskit::Role;
use egui::{Key, Pos2, Rect, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::chat::ChatArea;
use lucid_ui::areas::settings::security::net_status::NetView;
use lucid_ui::areas::{
    Area, AreaCtx, AreaId, Engine, EngineCall, EngineReply, EngineStream, Requests, ShellEvent,
    StreamCall,
};
use lucid_ui::shell::MIN_SIZE;
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use serde_json::json;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);

const DONE: &str = "{\"type\":\"token\",\"text\":\"ok\"}\n{\"type\":\"done\"}\n";
const SILENT: &str = "{\"type\":\"no-response\",\"model\":\"anthropic/claude-opus-5-5\",\"reason\":\"overloaded_error\"}\n{\"type\":\"done\"}\n";
const LIMIT: &str = "{\"type\":\"no-response\",\"model\":\"anthropic/claude-opus-5-5\",\"reason\":\"usage limit\",\"usageLimit\":true}\n{\"type\":\"done\"}\n";
const LIMIT_MID_RUN: &str = "{\"type\":\"token\",\"text\":\"half\"}\n{\"type\":\"done\",\"model\":\"anthropic/claude-opus-5-5\",\"usageLimit\":true}\n";
const WIRE: &str = "{\"type\":\"no-response\",\"model\":\"anthropic/claude-opus-5-5\",\"reason\":\"fetch failed: ECONNRESET\"}\n{\"type\":\"done\"}\n";

const CONFIG: &str = r#"{"ok":true,"data":[{"id":"model","currentValue":"anthropic/claude-opus-5-5","options":[{"value":"anthropic/claude-opus-5-5","name":"Claude Opus 5.5"},{"value":"anthropic/claude-sonnet-5-6","name":"Claude Sonnet 5.6"},{"value":"openai-codex/gpt-6-sol","name":"GPT 6 Sol"}]}]}"#;
const SWITCHED: &str = r#"{"ok":true,"data":[{"id":"model","currentValue":"anthropic/claude-sonnet-5-6","options":[]}]}"#;
const AUTH: &str = r#"{"ok":true,"data":{"majors":[{"id":"anthropic","name":"Anthropic · Claude","oauthId":"anthropic","canOauth":true,"oauthActive":true}],"others":[],"gateway":[]}}"#;
const FILES_ON: &str =
    r#"{"ok":true,"data":{"enabled":true,"files":10,"bytes":26214400,"retentionDays":7}}"#;
const OFFER: &str = r#"{"ok":true,"data":{"providerId":"anthropic","from":"Work","to":{"id":"oauth:b","name":"Home","kind":"oauth"}}}"#;

/// Turns answer from a queue (an empty one holds); every other call answers from its path, or is
/// held for the test.
#[derive(Default, Clone)]
struct Script {
    turns: Arc<Mutex<VecDeque<&'static str>>>,
    sent: Arc<Mutex<Vec<String>>>,
    calls: Arc<Mutex<Vec<EngineCall>>>,
    answers: Arc<Mutex<Vec<(&'static str, &'static str)>>>,
    held: Arc<Mutex<Vec<(String, EngineReply)>>>,
}

impl fmt::Debug for Script {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Script")
    }
}

impl Script {
    fn new(turns: &[&'static str]) -> Self {
        let s = Self::default();
        s.turns.lock().expect("lock").extend(turns);
        for (p, b) in [
            ("/api/config", CONFIG),
            ("/api/auth", AUTH),
            (
                "/api/local-providers",
                r#"{"ok":true,"data":{"providers":[]}}"#,
            ),
            ("/api/accounts/after-limit", r#"{"ok":true,"data":null}"#),
        ] {
            s.answers.lock().expect("lock").push((p, b));
        }
        s
    }

    fn answer(self, path: &'static str, body: &'static str) -> Self {
        let mut a = self.answers.lock().expect("lock");
        a.retain(|(p, _)| *p != path);
        a.push((path, body));
        drop(a);
        self
    }

    /// Holds `path` until [`Self::release`].
    fn hold(self, path: &str) -> Self {
        self.answers
            .lock()
            .expect("lock")
            .retain(|(p, _)| *p != path);
        self
    }

    fn release(&self, path: &str, body: &str) {
        let reply = {
            let mut held = self.held.lock().expect("lock");
            let i = held
                .iter()
                .position(|(p, _)| p == path)
                .expect("a held call");
            held.remove(i).1
        };
        reply(Ok(body.to_owned()));
    }

    fn posts(&self, path: &str) -> usize {
        self.calls
            .lock()
            .expect("lock")
            .iter()
            .filter(|c| c.path == path)
            .count()
    }

    /// The prompts that reached the engine.
    fn sent(&self) -> Vec<String> {
        self.sent.lock().expect("lock").clone()
    }
}

impl Engine for Script {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let path = call.path.clone();
        if path == "/api/chat" {
            let body: serde_json::Value =
                serde_json::from_str(call.body.as_deref().unwrap_or("{}")).expect("a JSON body");
            self.sent
                .lock()
                .expect("lock")
                .push(body["text"].as_str().unwrap_or_default().to_owned());
            if let Some(t) = self.turns.lock().expect("lock").pop_front() {
                return reply(Ok(t.to_owned()));
            }
        }
        self.calls.lock().expect("lock").push(call);
        let known = self
            .answers
            .lock()
            .expect("lock")
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, b)| *b);
        match known {
            Some(b) => reply(Ok(b.to_owned())),
            None => self.held.lock().expect("lock").push((path, reply)),
        }
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        stream_over(self, call)
    }
}

struct State {
    area: ChatArea,
    requests: Requests,
    engine: Script,
    palette: &'static Palette,
}

fn harness(engine: Script, size: Vec2, palette: &'static Palette) -> Harness<'static, State> {
    let state = State {
        area: ChatArea::default(),
        requests: Requests::default(),
        engine,
        palette,
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut State| {
            lucid_ui_kit::theme::apply(ui.ctx(), s.palette);
            let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
            // As the shell lays it out: the composer below, the thread above it.
            egui::Panel::bottom("composer").show(ui, |ui| s.area.composer_ui(ui, &ctx));
            egui::CentralPanel::default().show(ui, |ui| s.area.ui(ui, &ctx));
        },
        state,
    );
    h.run();
    h
}

fn wide(engine: Script) -> Harness<'static, State> {
    harness(engine, WIDE, theme::lucid_dark())
}

fn settle(h: &mut Harness<'static, State>) {
    for _ in 0..8 {
        h.step();
    }
}

fn send(h: &mut Harness<'static, State>, prompt: &str) {
    h.get_by_role(Role::MultilineTextInput).focus();
    h.step();
    h.get_by_role(Role::MultilineTextInput).type_text(prompt);
    h.step();
    h.key_press(Key::Enter);
    settle(h);
}

/// The link as the shell's monitor would report it.
fn link(h: &mut Harness<'static, State>, (state, stable): (&str, bool)) {
    let view = NetView::from_json(&json!({ "state": state, "stable": stable })).expect("a view");
    h.state().requests.set_net(
        Some(&view),
        lucid_ui::areas::settings::security::net_status::Readiness {
            engine: true,
            network: stable,
            models: true,
            settings: true,
        },
    );
    settle(h);
}

fn engine_of<'a>(h: &'a Harness<'static, State>) -> &'a Script {
    &h.state().engine
}

fn press_at(h: &mut Harness<'static, State>, at: Pos2) {
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    settle(h);
}

/// Two presses on `label` inside one frame, as a double click lands.
fn double_click(h: &mut Harness<'static, State>, label: &str) {
    h.get_by_label(label).scroll_to_me();
    settle(h);
    h.get_by_label(label).click();
    h.get_by_label(label).click();
    settle(h);
}

fn has(h: &Harness<'static, State>, label: &str) -> bool {
    h.query_by_label(label).is_some()
}

fn disabled(h: &Harness<'static, State>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn switch_and_retry_switches_once_and_sends_again_once_confirmed() {
    let engine = Script::new(&[SILENT, DONE]).hold("/api/setConfig");
    let mut h = wide(engine.clone());
    send(&mut h, "fix it");
    assert!(has(&h, "No response from Anthropic"));
    assert!(has(&h, "Pick another model\u{2026}"));
    assert!(has(&h, "Refresh providers"));
    assert!(has(&h, "GPT 6 Sol & retry"), "another provider");
    double_click(&mut h, "Claude Sonnet 5.6 & retry");
    assert_eq!(engine.posts("/api/setConfig"), 1);
    assert!(disabled(&h, "GPT 6 Sol & retry"), "one switch per card");
    assert_eq!(
        engine.sent(),
        ["fix it"],
        "nothing before the engine confirms"
    );
    engine.release("/api/setConfig", SWITCHED);
    settle(&mut h);
    assert_eq!(engine.sent(), ["fix it", "fix it"]);
    settle(&mut h);
    assert_eq!(engine.sent().len(), 2);
}

#[test]
fn a_late_switch_answer_sends_nothing_once_another_turn_ran() {
    let engine = Script::new(&[SILENT, DONE]).hold("/api/setConfig");
    let mut h = wide(engine.clone());
    send(&mut h, "first");
    double_click(&mut h, "Claude Sonnet 5.6 & retry");
    send(&mut h, "second");
    engine.release("/api/setConfig", SWITCHED);
    settle(&mut h);
    assert_eq!(engine.sent(), ["first", "second"]);
}

#[test]
fn a_refused_switch_sends_nothing_and_frees_the_buttons() {
    let engine = Script::new(&[SILENT]).hold("/api/setConfig");
    let mut h = wide(engine.clone());
    send(&mut h, "p");
    double_click(&mut h, "Claude Sonnet 5.6 & retry");
    engine.release("/api/setConfig", r#"{"ok":false,"error":"busy"}"#);
    settle(&mut h);
    assert_eq!(engine.sent(), ["p"]);
    assert!(!disabled(&h, "Claude Sonnet 5.6 & retry"));
}

#[test]
fn a_usage_limit_offers_the_other_account_and_sends_the_prompt_exactly_once() {
    let engine = Script::new(&[LIMIT, DONE])
        .answer("/api/accounts/after-limit", OFFER)
        .hold("/api/accounts/switch");
    let mut h = wide(engine.clone());
    send(&mut h, "long task");
    assert!(has(
        &h,
        "Work reached its usage limit. You can continue on Home; LUCID never switches accounts on its own."
    ));
    assert_eq!(engine.sent(), ["long task"], "never on its own");
    double_click(&mut h, "Continue on Home");
    assert_eq!(engine.posts("/api/accounts/switch"), 1);
    engine.release("/api/accounts/switch", r#"{"ok":true,"data":{}}"#);
    settle(&mut h);
    settle(&mut h);
    assert_eq!(engine.sent(), ["long task", "long task"]);
}

#[test]
fn a_failed_account_switch_sends_nothing_and_can_be_pressed_again() {
    let engine = Script::new(&[LIMIT])
        .answer("/api/accounts/after-limit", OFFER)
        .answer("/api/accounts/switch", r#"{"ok":false,"error":"no"}"#);
    let mut h = wide(engine.clone());
    send(&mut h, "p");
    h.get_by_label("Continue on Home").click();
    settle(&mut h);
    assert_eq!(engine.sent(), ["p"]);
    assert!(!disabled(&h, "Continue on Home"));
    assert!(
        h.state()
            .requests
            .take_toasts()
            .iter()
            .any(|t| t.title == "The account did not switch")
    );
}

#[test]
fn an_account_is_not_switched_under_a_running_turn() {
    // The second turn has no scripted answer, so it keeps running.
    let engine = Script::new(&[LIMIT]).answer("/api/accounts/after-limit", OFFER);
    let mut h = wide(engine.clone());
    send(&mut h, "first");
    send(&mut h, "second");
    h.get_by_label("Continue on Home").scroll_to_me();
    settle(&mut h);
    h.get_by_label("Continue on Home").click();
    settle(&mut h);
    assert_eq!(engine.posts("/api/accounts/switch"), 0);
    assert!(
        h.state()
            .requests
            .take_toasts()
            .iter()
            .any(|t| t.title == "A turn is still running")
    );
    assert!(!disabled(&h, "Continue on Home"), "stays for later");
}

#[test]
fn typing_the_waiting_prompt_again_stops_its_card() {
    let engine = Script::new(&[WIRE, DONE]);
    let mut h = wide(engine.clone());
    link(&mut h, ("online", false));
    send(&mut h, "p");
    assert!(has(&h, "Waiting for a stable connection"));
    send(&mut h, "p");
    link(&mut h, ("online", true));
    for _ in 0..4 {
        settle(&mut h);
    }
    assert_eq!(engine.sent(), ["p", "p"], "the card adds no third");
}

#[test]
fn refreshing_providers_waits_for_a_running_turn_and_says_when_it_failed() {
    let engine = Script::new(&[SILENT]).hold("/api/config/refresh");
    let mut h = wide(engine.clone());
    send(&mut h, "first");
    h.get_by_label("Refresh providers").scroll_to_me();
    settle(&mut h);
    h.get_by_label("Refresh providers").click();
    settle(&mut h);
    engine.release("/api/config/refresh", r#"{"ok":false,"error":"no"}"#);
    settle(&mut h);
    let said = h.state().requests.take_toasts();
    assert!(said.iter().any(|t| t.title == "Couldn't refresh providers"));
    // The second turn has no answer: it keeps running, and a restart would end it.
    send(&mut h, "second");
    h.get_by_label("Refresh providers").scroll_to_me();
    settle(&mut h);
    h.get_by_label("Refresh providers").click();
    settle(&mut h);
    assert_eq!(engine.posts("/api/config/refresh"), 1);
    let said = h.state().requests.take_toasts();
    assert!(said.iter().any(|t| t.title == "A turn is still running"));
}

#[test]
fn a_switch_with_a_draft_in_the_way_says_why_nothing_went_out() {
    let engine = Script::new(&[SILENT]).hold("/api/setConfig");
    let mut h = wide(engine.clone());
    send(&mut h, "p");
    double_click(&mut h, "Claude Sonnet 5.6 & retry");
    h.get_by_role(Role::MultilineTextInput).focus();
    settle(&mut h);
    h.get_by_role(Role::MultilineTextInput)
        .type_text("half a thought");
    settle(&mut h);
    engine.release("/api/setConfig", SWITCHED);
    settle(&mut h);
    assert_eq!(engine.sent(), ["p"]);
    assert!(
        h.state()
            .requests
            .take_toasts()
            .iter()
            .any(|t| t.title == "Switched")
    );
}

#[test]
fn typing_a_held_prompt_again_sends_it_once() {
    let engine = Script::new(&[DONE, DONE]);
    let mut h = wide(engine.clone());
    link(&mut h, ("offline", false));
    send(&mut h, "p");
    link(&mut h, ("online", false));
    send(&mut h, "p");
    link(&mut h, ("online", true));
    for _ in 0..4 {
        settle(&mut h);
    }
    assert_eq!(engine.sent(), ["p"]);
}

#[test]
fn without_another_account_the_card_stays_as_it_was() {
    let mut h = wide(Script::new(&[LIMIT]));
    send(&mut h, "p");
    assert!(has(&h, "No response from Anthropic"));
    assert!(h.query_by_label_contains("Continue on").is_none());
    assert!(
        h.query_by_label_contains("reached its usage limit")
            .is_none()
    );
}

#[test]
fn a_refused_key_is_not_done_and_names_the_account() {
    const REFUSED: &str = "{\"type\":\"token\",\"text\":\"401 Incorrect API key provided\"}\n{\"type\":\"done\",\"model\":\"anthropic/claude-opus-5-5\",\"providerStatus\":401}\n";
    let engine = Script::new(&[REFUSED]).answer(
        "/api/accounts",
        r#"{"ok":true,"data":{"anthropic":[{"id":"key:w","name":"Work","kind":"key","active":true}]}}"#,
    );
    let mut h = wide(engine);
    send(&mut h, "hello");
    assert!(has(&h, "Refused"), "not Done");
    assert!(!has(&h, "Done"));
    assert!(has(&h, "The provider refused the key or sign-in"));
    assert!(has(
        &h,
        "Anthropic answered 401. The account in use is \"Work\". Check the key or sign in again in Providers, or switch to another account."
    ));
    h.get_by_label("Open Providers").scroll_to_me();
    settle(&mut h);
    h.get_by_label("Open Providers").click();
    settle(&mut h);
    assert_eq!(h.state().requests.take_open(), Some(AreaId::Providers));
}

#[test]
fn a_usage_limit_after_output_adds_its_own_card() {
    let engine = Script::new(&[LIMIT_MID_RUN]).answer("/api/accounts/after-limit", OFFER);
    let mut h = wide(engine);
    send(&mut h, "p");
    assert!(has(&h, "half"));
    assert!(has(&h, "Usage limit reached"));
    assert!(has(&h, "Continue on Home"));
}

#[test]
fn an_offline_prompt_is_held_and_goes_out_once_when_the_link_is_back() {
    let engine = Script::new(&[DONE]);
    let mut h = wide(engine.clone());
    link(&mut h, ("offline", false));
    send(&mut h, "from the train");
    assert_eq!(engine.sent(), [""; 0], "held, not sent");
    assert!(
        has(&h, "from the train"),
        "the prompt shows, on an empty thread too"
    );
    assert!(has(&h, "Waiting for a stable connection"));
    assert!(has(
        &h,
        "You are offline, so your message has not been sent yet. It is kept here and goes out as soon as the connection is stable."
    ));
    h.get_by_label("Send now").click();
    settle(&mut h);
    assert_eq!(engine.sent(), [""; 0], "still offline");
    link(&mut h, ("online", false));
    assert_eq!(engine.sent(), [""; 0], "not stable yet");
    link(&mut h, ("online", true));
    settle(&mut h);
    assert_eq!(engine.sent(), ["from the train"]);
    assert!(
        !has(&h, "Waiting for a stable connection"),
        "the held card gave way to the turn"
    );
}

#[test]
fn a_held_prompt_with_a_skill_command_goes_out_once() {
    const COMMANDS: &str = r#"{"ok":true,"data":[{"name":"tidy","description":"Tidy","body":"Tidy up.","mode":"skill","spec_version":1,"created_at":0,"updated_at":0}]}"#;
    let engine = Script::new(&[DONE])
        .answer("/api/usercommand", COMMANDS)
        .answer("/api/commands", r#"{"ok":true,"data":[]}"#)
        .answer("/api/skills", r#"{"ok":true,"data":[]}"#)
        .answer("/api/skill", r#"{"ok":true,"data":{}}"#)
        .answer("/api/skill/activated", r#"{"ok":true,"data":{}}"#);
    let mut h = wide(engine.clone());
    link(&mut h, ("offline", false));
    send(&mut h, "fix /tidy the parser");
    assert_eq!(engine.sent(), [""; 0], "held");
    link(&mut h, ("online", true));
    for _ in 0..4 {
        settle(&mut h);
    }
    assert_eq!(engine.sent().len(), 1, "{:?}", engine.sent());
    assert_eq!(engine.posts("/api/skill"), 1, "the skill is turned on once");
}

#[test]
fn stop_waiting_keeps_the_prompt_and_sends_nothing() {
    let engine = Script::new(&[DONE]);
    let mut h = wide(engine.clone());
    link(&mut h, ("offline", false));
    send(&mut h, "never mind");
    h.get_by_label("Stop waiting").click();
    settle(&mut h);
    link(&mut h, ("online", true));
    assert_eq!(engine.sent(), [""; 0]);
    assert!(has(
        &h,
        "Stopped waiting. Nothing more will be sent; your message is above if you want to send it yourself."
    ));
    assert!(has(&h, "never mind"));
}

#[test]
fn a_new_session_gives_a_held_prompt_back_instead_of_sending_it_there() {
    let engine = Script::new(&[DONE]);
    let mut h = wide(engine.clone());
    link(&mut h, ("offline", false));
    send(&mut h, "keep me");
    let s = h.state_mut();
    let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
    Area::on_event(&mut s.area, &ShellEvent::SessionReset, &ctx);
    link(&mut h, ("online", true));
    assert_eq!(engine.sent(), [""; 0]);
    assert_eq!(
        h.get_by_role(Role::MultilineTextInput)
            .accesskit_node()
            .value()
            .as_deref(),
        Some("keep me")
    );
}

#[test]
fn a_network_failure_resends_twice_then_offers_another_model() {
    let engine = Script::new(&[WIRE, WIRE, WIRE]);
    let mut h = wide(engine.clone());
    link(&mut h, ("online", false));
    send(&mut h, "p");
    assert!(
        has(&h, "Waiting for a stable connection"),
        "the link's fault, not the model's"
    );
    assert!(!has(&h, "No response from Anthropic"));
    assert_eq!(engine.sent().len(), 1);
    link(&mut h, ("online", true));
    for _ in 0..6 {
        settle(&mut h);
    }
    assert_eq!(engine.sent(), ["p", "p", "p"], "two automatic resends");
    assert!(has(&h, "No response from Anthropic"), "then the model card");
}

/// A start that timed out is not the model's fault: LUCID waits, sends again twice, then offers
/// the restart.
#[test]
fn an_agent_that_never_started_is_resent_then_gets_the_engine_card() {
    const SLOW: &str = "{\"type\":\"no-response\",\"model\":\"claude\",\"reason\":\"acp: initialize timed out after 60s\"}\n{\"type\":\"done\"}\n";
    let engine = Script::new(&[SLOW, SLOW, SLOW]).answer(
        "/api/recovery/recover",
        r#"{"ok":true,"data":{"ok":true,"reason":"r"}}"#,
    );
    let mut h = wide(engine.clone());
    send(&mut h, "hello");
    assert!(has(&h, "LUCID is still starting up"));
    link(&mut h, ("online", true));
    for _ in 0..6 {
        settle(&mut h);
    }
    assert_eq!(engine.sent().len(), 3);
    assert!(has(&h, "The agent engine did not start"));
    assert!(h.query_by_label_contains("No response from").is_none());
    h.get_by_label("Restart agent").click();
    settle(&mut h);
    assert_eq!(engine.posts("/api/recovery/recover"), 1);
    assert!(
        h.state()
            .requests
            .take_toasts()
            .iter()
            .any(|t| t.title == "Agent restarted")
    );
}

/// Every card, at every window size the checklist names and in both themes: boxes keep their
/// distance, and the button at each place is the one that gets the press.
#[test]
fn cards_keep_their_spacing_and_stay_pressable_at_every_size() {
    let sizes = [
        NARROW,
        WIDE,
        Vec2::new(1920.0, 1080.0),
        Vec2::new(2560.0, 1440.0),
    ];
    for (theme_name, palette) in [
        ("dark", theme::lucid_dark()),
        ("light", theme::lucid_light()),
    ] {
        for size in sizes {
            for (what, turn, button) in [
                ("limit", LIMIT, "Continue on Home"),
                ("silent", SILENT, "Pick another model\u{2026}"),
                ("standby", WIRE, "Send now"),
                ("held", DONE, "Stop waiting"),
            ] {
                let engine = Script::new(&[turn])
                    .answer("/api/accounts/after-limit", OFFER)
                    .hold("/api/accounts/switch");
                let mut h = harness(engine, size, palette);
                if what == "standby" {
                    link(&mut h, ("online", false));
                } else if what == "held" {
                    link(&mut h, ("offline", false));
                }
                send(&mut h, "fix the crash in the parser");
                settle(&mut h);
                let report = audit_harness(&h);
                assert!(
                    report.is_clean(),
                    "{what} {theme_name} {size:?}: {report:?}"
                );
                h.get_by_label(button).scroll_to_me();
                settle(&mut h);
                let at = h.get_by_label(button).rect();
                assert!(
                    Rect::from_min_size(Pos2::ZERO, size).contains_rect(at),
                    "{what} {size:?}: {button} at {at:?}"
                );
                if let Ok(dir) = std::env::var("GAPS_SHOTS")
                    && size == NARROW
                {
                    let img = h.render().expect("render");
                    img.save(format!("{dir}/{what}-after-{theme_name}.png"))
                        .expect("save");
                }
                // A pointer press where the button shows reaches it: nothing lies over it.
                press_at(&mut h, at.center());
                let reached = match what {
                    "limit" => engine_of(&h).posts("/api/accounts/switch") == 1,
                    "silent" => h.state().requests.take_open() == Some(AreaId::Providers),
                    "standby" => engine_of(&h).sent().len() == 2,
                    _ => has(
                        &h,
                        "Stopped waiting. Nothing more will be sent; your message is above if you want to send it yourself.",
                    ),
                };
                assert!(
                    reached,
                    "{what} {theme_name} {size:?}: the press did not arrive"
                );
            }
        }
    }
}

#[derive(Debug)]
struct Dropped(PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

/// A running turn takes no images, and the engine says that it took nothing of the message: text and image are in the
/// box again and go out with the next Enter. `GAPS_SHOTS=<dir>` keeps a picture.
#[test]
fn a_message_that_came_back_is_ready_to_be_sent_again_at_every_size() {
    // The words of lucid-engine's `IMAGES_NOT_ADDED`.
    let note = "Your message was not added to the running turn: it takes text only. The message is back in the box with its images; send it when the turn is over.";
    let returned = json!({ "type": "note", "text": note, "returned": true });
    let turn: &'static str = format!("{returned}\n{{\"type\":\"done\"}}\n").leak();
    let picture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../.github/assets/remote-pwa-session.png"
    );
    for (theme_name, palette) in [
        ("dark", theme::lucid_dark()),
        ("light", theme::lucid_light()),
    ] {
        for size in [
            NARROW,
            WIDE,
            Vec2::new(1920.0, 1080.0),
            Vec2::new(2560.0, 1440.0),
        ] {
            let what = format!("{theme_name} {size:?}");
            let engine = Script::new(&[turn, DONE]).answer("/api/attachments/policy", FILES_ON);
            let mut h = harness(engine, size, palette);
            let dropped = Arc::new(Dropped(picture.into()));
            h.input_mut().dropped_files.push(dropped);
            let end = Instant::now() + Duration::from_secs(60);
            while !has(&h, "Remove image") {
                assert!(Instant::now() < end, "{what}: no image");
                std::thread::sleep(Duration::from_millis(5));
                h.step();
            }
            send(&mut h, "What is wrong in this picture?");
            if let Ok(dir) = std::env::var("GAPS_SHOTS")
                && size == NARROW
            {
                let shot = h.render().expect("render");
                shot.save(format!("{dir}/rust-{theme_name}.png"))
                    .expect("save");
            }
            let in_the_box = h.get_by_role(Role::MultilineTextInput).value();
            assert_eq!(
                in_the_box.as_deref(),
                Some("What is wrong in this picture?"),
                "{what}"
            );
            assert!(has(&h, note), "{what}: it does not say why");
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{what}: {report:?}");
            let remove = h.get_by_label("Remove image").rect();
            assert!(
                Rect::from_min_size(Pos2::ZERO, size).contains_rect(remove),
                "{what}: {remove:?}"
            );
            h.get_by_role(Role::MultilineTextInput).focus();
            h.step();
            h.key_press(Key::Enter);
            settle(&mut h);
            assert_eq!(engine_of(&h).sent().len(), 2, "{what}: it goes out again");
            assert!(!has(&h, "Remove image"), "{what}: with its image");
        }
    }
}

/// Tab reaches a card's button and Enter presses it, once.
#[test]
fn a_card_button_works_from_the_keyboard() {
    let engine = Script::new(&[LIMIT, DONE])
        .answer("/api/accounts/after-limit", OFFER)
        .hold("/api/accounts/switch");
    let mut h = wide(engine.clone());
    send(&mut h, "p");
    h.get_by_label("Continue on Home").focus();
    settle(&mut h);
    h.key_press(Key::Enter);
    settle(&mut h);
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_eq!(engine.posts("/api/accounts/switch"), 1);
}
