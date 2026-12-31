// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Closing asks first when it would lose work: a draft, a running turn, a working agent. The close
//! arrives as `close_requested`, the one signal of the title bar, Alt+F4 and the window manager.

use std::sync::{Arc, Mutex};

use egui::accesskit::Role;
use egui::{Key, Modifiers, Vec2, ViewportCommand, ViewportEvent, ViewportId};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use lucid_ui::areas::{
    AreaId, Engine, EngineCall, EngineReply, EngineStream, StreamCall, StreamSink,
};
use lucid_ui::shell::{MIN_SIZE, START_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;

const DRAFT: &str = "You have an unsent prompt in the composer. Closing now loses it.";
const STATUS: &str = include_str!("../../../fixtures/lucid-ui/fleet/lane/status.json");
const TURN: &str = "A turn is still streaming and will be cut off. Closing now loses it.";
const AGENT: &str = "An agent is still working and will be cut off.";

/// An engine that hangs: no call is answered and no turn ends.
#[derive(Debug, Default, Clone)]
struct Hung {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    /// Answers the Fleet status, for a test that needs a card.
    fleet: bool,
    turns: Arc<Mutex<Vec<StreamSink>>>,
}

impl Engine for Hung {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if self.fleet && call.path == "/api/fleet/status" {
            reply(Ok(STATUS.to_owned()));
        }
        self.calls.lock().expect("lock").push(call);
    }
    fn is_running(&self) -> bool {
        true
    }
    fn stream(&self, _call: StreamCall) -> EngineStream {
        let (stream, sink) = EngineStream::new();
        self.turns.lock().expect("lock").push(sink);
        stream
    }
}

fn open(engine: &Hung, theme: &str, size: [f32; 2]) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(engine.clone()));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(Vec2::from(size))
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run_steps(4);
    h
}

fn type_prompt(h: &mut Harness<'static, Shell>, text: &str) {
    h.event(egui::Event::Text(text.to_owned()));
    h.run_steps(3);
}

/// Asks the window to close; whether the close was held back.
fn close(h: &mut Harness<'static, Shell>) -> bool {
    h.input_mut()
        .viewports
        .entry(ViewportId::ROOT)
        .or_default()
        .events
        .push(ViewportEvent::Close);
    h.step();
    let held = sent(h, &ViewportCommand::CancelClose);
    h.run_steps(3);
    held
}

fn sent(h: &Harness<'static, Shell>, command: &ViewportCommand) -> bool {
    h.output()
        .viewport_output
        .get(&ViewportId::ROOT)
        .is_some_and(|v| v.commands.contains(command))
}

fn asks(h: &Harness<'static, Shell>) -> usize {
    h.query_all_by_label("Close anyway").count()
}

#[test]
fn nothing_to_lose_closes_at_once() {
    let mut h = open(&Hung::default(), "lucid-dark", START_SIZE);
    assert!(!close(&mut h));
    assert_eq!(asks(&h), 0);
    // Spaces are not a prompt.
    type_prompt(&mut h, "   ");
    assert!(!close(&mut h));
}

#[test]
fn what_was_typed_under_the_splash_is_asked_about() {
    let mut shell = Shell::new(Box::new(Hung::default()));
    shell.type_ahead(vec![egui::Event::Text("fix the login test".to_owned())]);
    // As the splash does it: the shell is asked and shows its question, and is not drawn.
    let mut h = Harness::builder()
        .with_size(Vec2::from(START_SIZE))
        .build_ui_state(
            |ui, shell: &mut Shell| {
                shell.logic(ui.ctx());
                shell.close_question(ui);
            },
            shell,
        );
    h.run_steps(2);
    assert!(close(&mut h), "held back");
    assert!(h.query_by_label_contains(DRAFT).is_some());
}

#[test]
fn keys_that_write_nothing_do_not_hold_the_splash() {
    let mut shell = Shell::new(Box::new(Hung::default()));
    shell.type_ahead(vec![
        egui::Event::Text("  ".to_owned()),
        egui::Event::Key {
            key: Key::Backspace,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        },
    ]);
    let mut h = Harness::builder()
        .with_size(Vec2::from(START_SIZE))
        .build_ui_state(|ui, shell: &mut Shell| shell.logic(ui.ctx()), shell);
    h.run_steps(2);
    assert!(!close(&mut h));
}

#[test]
fn a_draft_is_asked_about_once_and_stay_keeps_it() {
    for theme in ["lucid-dark", "lucid-light"] {
        for size in [MIN_SIZE, START_SIZE, [1920.0, 1080.0], [2560.0, 1440.0]] {
            let mut h = open(&Hung::default(), theme, size);
            type_prompt(&mut h, "fix the login test");
            assert!(close(&mut h), "held back");
            assert!(h.query_by_label_contains(DRAFT).is_some());
            assert!(close(&mut h), "asked again, still held");
            assert_eq!(asks(&h), 1, "one question");
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{theme} {size:?}: {report:?}");
            // A real press on the button reaches it: nothing lies over the dialog.
            h.get_by_label("Stay").click();
            h.run_steps(3);
            assert_eq!(asks(&h), 0);
            // The keyboard went back to the message box.
            type_prompt(&mut h, " now");
            assert!(
                h.query_all_by_value("fix the login test now").count() > 0,
                "typed on"
            );
            assert!(close(&mut h), "it still asks");
            // "Stay" has the keyboard: Enter loses nothing.
            h.key_press(Key::Enter);
            h.run_steps(3);
            assert_eq!(asks(&h), 0, "Enter is Stay");
            assert!(close(&mut h));
            h.key_press_modifiers(Modifiers::NONE, Key::Escape);
            h.run_steps(3);
            assert_eq!(asks(&h), 0, "Escape is Stay");
        }
    }
}

/// Typing while the question is up must not send the draft, and "Close anyway" closes although the
/// engine answers nothing.
#[test]
fn close_anyway_closes_over_a_hung_engine() {
    let engine = Hung::default();
    let mut h = open(&engine, "lucid-dark", START_SIZE);
    type_prompt(&mut h, "half a thought");
    assert!(close(&mut h));
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(
        engine.turns.lock().expect("lock").is_empty(),
        "nothing was sent"
    );
    assert_eq!(asks(&h), 0, "Enter pressed Stay");
    assert!(close(&mut h));
    h.get_by_label("Close anyway").click();
    h.step();
    assert!(sent(&h, &ViewportCommand::Close));
    assert!(!close(&mut h), "the close it asked for goes through");
}

#[test]
fn a_running_turn_and_a_working_agent_are_asked_about() {
    let engine = Hung::default();
    let mut h = open(&engine, "lucid-dark", MIN_SIZE);
    type_prompt(&mut h, "go");
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(engine.turns.lock().expect("lock").len(), 1, "sent");
    h.state_mut().set_working_agents(1);
    assert!(close(&mut h));
    assert!(
        h.query_by_label_contains(TURN).is_some(),
        "the turn comes first"
    );

    let mut h = open(&Hung::default(), "lucid-dark", MIN_SIZE);
    type_prompt(&mut h, "a draft");
    h.state_mut().set_working_agents(2);
    assert!(close(&mut h));
    assert!(h.query_by_label_contains(AGENT).is_some());
    assert!(
        h.query_by_label_contains("unsent prompt in the composer")
            .is_some(),
        "and where the draft is"
    );
}

/// The question lies over Settings, a floating Ask Lucid and the Fleet window: a real press reaches
/// its buttons, and Escape closes the question only.
#[test]
fn the_question_lies_over_everything_open() {
    for size in [MIN_SIZE, START_SIZE, [1920.0, 1080.0], [2560.0, 1440.0]] {
        let mut h = open(&Hung::default(), "lucid-light", size);
        h.state_mut().set_working_agents(1);
        let shortcut = |h: &mut Harness<'static, Shell>, area: AreaId| {
            let nav = h.state().nav().open(area);
            h.state_mut().set_nav(nav);
            h.run_steps(4);
        };
        shortcut(&mut h, AreaId::Fleet);
        shortcut(&mut h, AreaId::AskLucid);
        shortcut(&mut h, AreaId::Settings);
        let under = h.state().nav();
        assert!(close(&mut h));
        h.key_press(Key::Escape);
        h.run_steps(3);
        assert_eq!(asks(&h), 0, "Escape closed the question");
        assert_eq!(h.state().nav(), under, "and nothing under it");
        assert!(close(&mut h));
        h.get_by_label("Stay").click();
        h.run_steps(3);
        assert_eq!(asks(&h), 0, "the press reached it");
        assert!(close(&mut h));
        // The title bar learns the width of its right group over a few frames.
        h.run_steps(8);
        let report = audit_harness(&h);
        assert!(report.is_clean(), "{size:?}: {report:?}");
    }
}

fn says(h: &Harness<'static, Shell>, words: &str) -> bool {
    h.query_by_label_contains(words).is_some()
}

/// Ask Lucid keeps a draft of its own, and closing names it. He floats above every dialog by
/// default, so the question has to lie above him: a real press reaches its buttons.
#[test]
fn unsent_text_in_ask_lucid_is_asked_about() {
    for theme in ["lucid-dark", "lucid-light"] {
        for size in [MIN_SIZE, START_SIZE, [1920.0, 1080.0], [2560.0, 1440.0]] {
            let mut h = open(&Hung::default(), theme, size);
            h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::L);
            h.run_steps(4);
            h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
                .type_text("how do I");
            h.run_steps(3);
            for dock in ["Dock right", "Dock bottom", "Float"] {
                h.get_by_label(dock).click();
                h.run_steps(4);
                asks_about_ask_lucid(&mut h, &format!("{theme} {size:?} {dock}"));
            }
        }
    }
}

fn asks_about_ask_lucid(h: &mut Harness<'static, Shell>, at: &str) {
    assert!(close(h), "{at}: held back");
    assert!(
        says(
            h,
            "You have unsent text in Ask Lucid. Closing now loses it."
        ),
        "{at}: names the place"
    );
    let report = audit_harness(h);
    assert!(report.is_clean(), "{at}: {report:?}");
    let layer = |h: &Harness<'static, Shell>, button: &str| {
        h.ctx.layer_id_at(h.get_by_label(button).rect().center())
    };
    let own = Some(egui::LayerId::new(
        egui::Order::Debug,
        egui::Id::unique("lucid-close-guard"),
    ));
    for button in ["Stay", "Close anyway"] {
        assert_eq!(layer(h, button), own, "{at}: {button} is covered");
    }
    h.get_by_label("Stay").click();
    h.run_steps(3);
    assert_eq!(asks(h), 0, "{at}: the press reached Stay");
}

/// A Fleet card's box, with the turn and the other boxes: every place is named.
#[test]
fn unsent_text_in_a_fleet_agents_box_is_named() {
    let engine = Hung {
        fleet: true,
        ..Hung::default()
    };
    let mut h = open(&engine, "lucid-dark", [1920.0, 1080.0]);
    let nav = h.state().nav().open(AreaId::Fleet);
    h.state_mut().set_nav(nav);
    h.run_steps(4);
    let card = h
        .query_all_by_label("Prompt this agent")
        .next()
        .expect("a card");
    card.focus();
    h.run_steps(2);
    h.query_all_by_label("Prompt this agent")
        .next()
        .expect("a card")
        .type_text("and then");
    h.run_steps(3);
    assert!(close(&mut h));
    assert!(says(
        &h,
        "You have unsent text in the box of agent \"api-server\" and a staged prompt."
    ));
}

/// A minimized or covered window is not drawn: eframe runs `App::logic` only, and the close is
/// decided there. The question shows once the window is up again.
#[test]
fn a_hidden_window_is_held_and_asks_when_shown() {
    let mut h = open(&Hung::default(), "lucid-dark", START_SIZE);
    type_prompt(&mut h, "a draft");
    let mut input = egui::RawInput::default();
    let hidden = input.viewports.entry(ViewportId::ROOT).or_default();
    hidden.minimized = Some(true);
    hidden.events.push(ViewportEvent::Close);
    let ctx = h.ctx.clone();
    let shell = h.state_mut();
    let out = ctx.run_logic(&input, |ctx| shell.logic(ctx));
    let sent = &out.viewport_commands[&ViewportId::ROOT];
    for command in [
        ViewportCommand::CancelClose,
        ViewportCommand::Minimized(false),
        ViewportCommand::Focus,
    ] {
        assert!(sent.contains(&command), "{command:?}: {sent:?}");
    }
    h.run_steps(3);
    assert!(says(&h, DRAFT));
    assert!(h.get_by_label("Stay").is_focused(), "with its ring");
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(asks(&h), 0, "Enter is Stay");
}

/// A second prompt sent mid-turn is in neither the box nor the thread: first in the
/// hold-or-push choice, then staged above the box.
#[test]
fn a_prompt_that_waits_is_asked_about() {
    let engine = Hung::default();
    let mut h = open(&engine, "lucid-dark", START_SIZE);
    for text in ["first", "second"] {
        type_prompt(&mut h, text);
        h.key_press(Key::Enter);
        h.run_steps(4);
    }
    assert_eq!(engine.turns.lock().expect("lock").len(), 1, "one was sent");
    for stage in ["Queue for next turn", ""] {
        assert!(close(&mut h));
        assert!(says(&h, "unsent text in a staged prompt"));
        h.get_by_label("Stay").click();
        h.run_steps(3);
        if !stage.is_empty() {
            h.get_by_label(stage).click();
            h.run_steps(4);
        }
    }
}

#[test]
fn a_restart_the_app_asked_for_is_not_asked_about() {
    let mut h = open(&Hung::default(), "lucid-dark", START_SIZE);
    type_prompt(&mut h, "a draft");
    h.state_mut().allow_close();
    assert!(!close(&mut h));
}

/// A click on a notification: the agent opens as from its "Needs you" row, over an open dialog.
#[test]
fn a_clicked_notification_opens_the_agent() {
    let engine = Hung::default();
    let mut h = open(&engine, "lucid-dark", START_SIZE);
    let nav = h.state().nav().open(AreaId::Settings);
    h.state_mut().set_nav(nav);
    h.run_steps(3);
    h.state_mut().open_agent("lane-7");
    h.run_steps(4);
    assert!(h.state().nav().overlay().is_none(), "Settings is closed");
    let calls = engine.calls.lock().expect("lock");
    for path in ["/api/fleet/promote", "/api/attention/ack"] {
        assert!(
            calls
                .iter()
                .any(|c| c.path == path && c.body.as_deref().is_some_and(|b| b.contains("lane-7"))),
            "{path}"
        );
    }
}

/// A prompt staged behind a working Fleet agent is in no box: closing loses it too.
#[test]
fn a_prompt_staged_on_a_fleet_agent_is_named() {
    let engine = Hung {
        fleet: true,
        ..Hung::default()
    };
    let mut h = open(&engine, "lucid-dark", [1920.0, 1080.0]);
    let nav = h.state().nav().open(AreaId::Fleet);
    h.state_mut().set_nav(nav);
    h.run_steps(4);
    assert!(close(&mut h));
    assert!(says(&h, "unsent text in a staged prompt"));
}

/// The title bar's X takes the focus before the question opens: "Stay" and Escape give it back
/// to the box it was in.
#[test]
fn stay_gives_the_box_back_after_the_window_button() {
    let engine = Hung {
        fleet: true,
        ..Hung::default()
    };
    for stay in ["click", "escape"] {
        let mut h = open(&engine, "lucid-dark", [1920.0, 1080.0]);
        let nav = h.state().nav().open(AreaId::Fleet);
        h.state_mut().set_nav(nav);
        h.run_steps(4);
        let card = |h: &Harness<'static, Shell>| {
            h.query_all_by_label("Prompt this agent")
                .next()
                .expect("a card")
                .rect()
                .center()
        };
        let press = |h: &mut Harness<'static, Shell>, at: egui::Pos2| {
            h.event(egui::Event::PointerMoved(at));
            h.step();
            for pressed in [true, false] {
                h.event(egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                });
                h.step();
            }
            h.run_steps(2);
        };
        let at = card(&h);
        press(&mut h, at);
        type_prompt(&mut h, "fix");
        let x = h.get_by_label("Close window").rect().center();
        press(&mut h, x);
        assert!(close(&mut h));
        if stay == "click" {
            let at = h.get_by_label("Stay").rect().center();
            press(&mut h, at);
        } else {
            h.key_press(Key::Escape);
        }
        h.run_steps(3);
        type_prompt(&mut h, " it");
        assert!(
            h.query_all_by_value("fix it").count() > 0,
            "{stay}: typed on"
        );
    }
}
