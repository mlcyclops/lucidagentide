// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Preview beside the chat in the whole window: what a turn hands it, and opening and closing.

mod preview_fake;

use egui::accesskit::Role;
use egui::{Key, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lucid_api::ChatEvent;
use lucid_ui::areas::{AreaId, Engine, EngineCall, EngineReply, EngineStream, StreamCall};
use lucid_ui::shell::Shell;
use preview_fake::Fake;
use serde_json::json;

/// The Preview answers of [`Fake`], and turns that hand over `events`.
#[derive(Debug, Clone)]
struct Turns {
    fake: Fake,
    events: Vec<serde_json::Value>,
}

impl Engine for Turns {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.fake.call(call, reply);
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, _: StreamCall) -> EngineStream {
        let (stream, sink) = EngineStream::new();
        for event in &self.events {
            sink.push(ChatEvent::Other(event.clone()));
        }
        sink.push(ChatEvent::Done {
            text: Some("Finished.".into()),
            model: None,
            usage_limit: None,
            provider_status: None,
        });
        sink.finish(Ok(()));
        stream
    }
}

fn shell(events: Vec<serde_json::Value>) -> Harness<'static, Shell> {
    let engine = Turns {
        fake: Fake::default(),
        events,
    };
    let mut h = Harness::builder()
        .with_size(Vec2::new(1320.0, 860.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), Shell::new(Box::new(engine)));
    h.run_steps(4);
    h
}

fn send(h: &mut Harness<'static, Shell>) {
    let field = h.get_by_role(Role::MultilineTextInput);
    field.focus();
    field.type_text("write the page");
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(6);
}

fn press(h: &mut Harness<'static, Shell>, name: &str) {
    h.get_by_role_and_label(Role::Button, name).click();
    h.run_steps(4);
}

fn shows(h: &Harness<'static, Shell>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

#[test]
fn a_file_the_turn_hands_over_waits_on_the_agent_tab_and_never_opens_the_panel() {
    let mut h = shell(vec![
        json!({"type": "preview-available", "path": "/tmp/agent.md"}),
    ]);
    send(&mut h);
    assert_eq!(h.state().nav().main(), AreaId::Chat);
    press(&mut h, "Preview");
    assert_eq!(h.state().nav().main(), AreaId::Preview);
    assert!(shows(&h, "Written by the agent."));
}

#[test]
fn the_panel_sits_beside_the_chat_and_closing_it_gives_the_room_back() {
    let mut h = shell(Vec::new());
    let field = |h: &Harness<'static, Shell>| h.get_by_role(Role::MultilineTextInput).rect();
    let alone = field(&h);
    press(&mut h, "Preview");
    let beside = field(&h);
    let panel = h.get_by_label("Open a local file").rect();
    assert!(beside.right() < panel.left(), "{beside:?} {panel:?}");
    assert!(beside.width() < alone.width());

    press(&mut h, "Close Preview");
    assert_eq!(h.state().nav().main(), AreaId::Chat);
    assert!(h.query_by_label("Open a local file").is_none());
    // Opening it put the sessions away, as in the original, so there is more room than before.
    assert!(field(&h).width() >= alone.width());
}

#[test]
fn activity_shows_in_an_open_panel_for_a_while_and_never_opens_a_closed_one() {
    let activity = json!({"type": "preview-activity", "label": "Testing the preview"});
    let mut h = shell(vec![activity]);
    send(&mut h);
    assert_eq!(h.state().nav().main(), AreaId::Chat);
    press(&mut h, "Preview");
    assert!(!shows(&h, "Testing the preview"), "it happened before");

    send(&mut h);
    assert!(shows(&h, "Testing the preview"));
    // 60 steps a second; the pill stays 4.5 s.
    h.run_steps(300);
    assert!(!shows(&h, "Testing the preview"));
}
