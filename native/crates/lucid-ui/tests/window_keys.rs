// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The screens together in one window: one Escape closes one thing, the thing in front, and the Fleet
//! button brings a minimized dock back.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use egui::accesskit::Role;
use egui::{Key, Modifiers, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_api::ChatEvent;
use lucid_ui::areas::{
    AreaId, Engine, EngineCall, EngineReply, EngineStream, StreamCall, StreamSink,
};
use lucid_ui::shell::Shell;
use serde_json::{Value, json};

const PILL: &str = "Restore the fleet panel";
const EMPTY: &str = include_str!("../../../fixtures/lucid-ui/fleet/status_empty.json");
const BOARDS: &str = include_str!("../../../fixtures/lucid-ui/fleet/boards_none.json");

/// Keeps every answer open but the Fleet's, the commands' and, when set, the first start's.
#[derive(Default, Clone)]
struct Fake {
    first_start: bool,
    held: Arc<Mutex<Vec<(String, EngineReply)>>>,
    sinks: Arc<Mutex<Vec<StreamSink>>>,
}

impl fmt::Debug for Fake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Fake")
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let ok = |data: &Value| json!({ "ok": true, "data": data }).to_string();
        let body = match call.path.as_str() {
            "/api/fleet/status" => EMPTY.to_owned(),
            "/api/fleet/boards" => BOARDS.to_owned(),
            "/api/commands" => ok(&json!([{ "name": "deploy", "description": "Ship it" }])),
            "/api/settings" if self.first_start => ok(&json!({
                "role": null,
                "attribution": { "decided": true, "workstation": "box", "allowSkip": true },
            })),
            _ => {
                lock(&self.held).push((call.path, reply));
                return;
            }
        };
        reply(Ok(body));
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, _call: StreamCall) -> EngineStream {
        let (stream, sink) = EngineStream::new();
        lock(&self.sinks).push(sink);
        stream
    }
}

impl Fake {
    /// Answers what waits, but for `still`: nothing is locked down, stored or listed.
    fn known(&self, still: &[&str]) {
        let held = std::mem::take(&mut *lock(&self.held));
        for (path, reply) in held {
            if still.contains(&path.as_str()) {
                lock(&self.held).push((path, reply));
                continue;
            }
            let data = match path.as_str() {
                "/api/asksage" => json!({ "only": false }),
                "/api/managed" => json!({ "asksageOnly": false }),
                "/api/config" => json!([]),
                _ => json!({}),
            };
            reply(Ok(json!({ "ok": true, "data": data }).to_string()));
        }
    }
}

type Window = Harness<'static, Shell>;

fn window(engine: Fake) -> Window {
    let mut shell = Shell::new(Box::new(engine));
    shell.set_theme("lucid-dark");
    let mut h = Harness::builder()
        .with_size(Vec2::new(1320.0, 860.0))
        .with_step_dt(0.1)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run_steps(6);
    h
}

fn open(h: &mut Window, id: AreaId) {
    let nav = h.state().nav().open(id);
    h.state_mut().set_nav(nav);
    h.run_steps(6);
}

fn escape(h: &mut Window) {
    h.key_press(Key::Escape);
    h.run_steps(5);
}

fn has(h: &Window, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

fn type_in_composer(h: &mut Window, text: &str) {
    let field = |h: &Window| h.get_by_role(Role::MultilineTextInput).focus();
    field(h);
    h.run_steps(2);
    h.get_by_role(Role::MultilineTextInput).type_text(text);
    h.run_steps(4);
}

#[test]
fn escape_closes_a_dialog_before_the_fleet_under_it() {
    let mut h = window(Fake::default());
    open(&mut h, AreaId::Fleet);
    open(&mut h, AreaId::Settings);
    escape(&mut h);
    assert_eq!(h.state().nav().overlay(), None, "Settings closed");
    assert!(!has(&h, PILL), "the Fleet stayed");
    escape(&mut h);
    assert!(has(&h, PILL), "the next Escape is the Fleet's");
}

#[test]
fn escape_closes_search_before_the_fleet_under_it() {
    let mut h = window(Fake::default());
    open(&mut h, AreaId::Fleet);
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run_steps(5);
    assert!(h.query_by_role(Role::SearchInput).is_some() || has(&h, "Search LUCID"));
    escape(&mut h);
    assert!(!has(&h, PILL), "the Fleet stayed");
    escape(&mut h);
    assert!(has(&h, PILL));
}

#[test]
fn escape_closes_the_command_list_before_the_fleet_beside_it() {
    let mut h = window(Fake::default());
    open(&mut h, AreaId::Fleet);
    type_in_composer(&mut h, "/dep");
    let listed = |h: &Window| h.query_all_by_role(Role::ListBoxOption).count() > 0;
    assert!(listed(&h));
    escape(&mut h);
    assert!(!listed(&h));
    assert!(!has(&h, PILL), "the Fleet stayed");
}

#[test]
fn escape_answers_the_role_question_before_the_fleet_under_it() {
    let engine = Fake {
        first_start: true,
        ..Fake::default()
    };
    let mut h = window(engine.clone());
    open(&mut h, AreaId::Fleet);
    engine.known(&[]);
    h.run_steps(6);
    let asked = |h: &Window| h.query_all_by_label_contains("what's your role").count() > 0;
    assert!(asked(&h));
    // What just came up takes no key for half a second.
    h.run_steps(8);
    escape(&mut h);
    assert!(!asked(&h), "skipped");
    assert!(!has(&h, PILL), "the Fleet stayed");
}

#[test]
fn escape_leaves_the_check_in_card_open_under_a_dialog() {
    let engine = Fake::default();
    let mut h = window(engine.clone());
    type_in_composer(&mut h, "Long task");
    h.key_press(Key::Enter);
    h.run_steps(3);
    lock(&engine.sinks)
        .last()
        .expect("a stream")
        .push(ChatEvent::from_value(
            json!({ "type": "thinking", "text": "Hm" }),
        ));
    h.run_steps(3);
    h.get_by_label("Check in").click();
    h.run_steps(3);
    assert!(has(&h, "Check-in"));
    open(&mut h, AreaId::Settings);
    escape(&mut h);
    assert_eq!(h.state().nav().overlay(), None, "Settings closed");
    assert!(has(&h, "Check-in"), "the card stayed");
    escape(&mut h);
    assert!(!has(&h, "Check-in"));
}

#[test]
fn escape_closes_ask_lucid_before_the_fleet_beside_it() {
    let mut h = window(Fake::default());
    open(&mut h, AreaId::Fleet);
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::L);
    h.run_steps(8);
    let shown = |h: &Window| has(h, "Close Ask Lucid");
    assert!(shown(&h));
    escape(&mut h);
    assert!(!shown(&h), "Ask Lucid closed");
    assert!(!has(&h, PILL), "the Fleet stayed");
}

#[test]
fn the_fleet_button_brings_a_minimized_dock_back() {
    let mut h = window(Fake::default());
    let press = |h: &mut Window| {
        h.get_by_role_and_label(Role::Button, "LUCID Fleet - hub and agents")
            .click();
        h.run_steps(6);
    };
    press(&mut h);
    assert!(has(&h, "+ Agent"));
    escape(&mut h);
    assert!(has(&h, PILL));
    press(&mut h);
    assert!(!has(&h, PILL), "no longer minimized");
    assert!(has(&h, "+ Agent"), "the dock is back");
    press(&mut h);
    assert!(!has(&h, "+ Agent") && !has(&h, PILL), "a shown dock closes");
}

/// Tab walks the title bar, the rail, the message box and the Fleet, and comes round again.
#[test]
fn tab_runs_through_every_part_of_the_window() {
    let mut h = window(Fake::default());
    open(&mut h, AreaId::Fleet);
    let mut seen: Vec<String> = Vec::new();
    for _ in 0..250 {
        h.key_press(Key::Tab);
        h.run_steps(2);
        let node = h.query_by(|n| n.is_focused() && n.role() != Role::Window);
        let name = node.map_or_else(String::new, |n| {
            let n = n.accesskit_node();
            format!("{:?} {}", n.role(), n.label().unwrap_or_default())
        });
        if seen.len() > 5 && seen.first() == Some(&name) {
            break;
        }
        seen.push(name);
    }
    assert!(seen.len() < 250, "it comes round: {seen:?}");
    for part in ["Search", "Settings", "MultilineTextInput", "+ Agent"] {
        assert!(seen.iter().any(|s| s.contains(part)), "{part}: {seen:?}");
    }
}

/// The window has no other frame: a dialog over everything must not keep it from being closed or moved.
#[test]
fn the_window_can_be_closed_under_a_first_start_question() {
    let engine = Fake {
        first_start: true,
        ..Fake::default()
    };
    let mut h = window(engine.clone());
    engine.known(&[]);
    h.run_steps(6);
    assert!(h.query_all_by_label_contains("what's your role").count() > 0);
    let at = h.get_by_label("Close window").rect().center();
    h.hover_at(at);
    h.run_steps(2);
    h.drag_at(at);
    h.step();
    h.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    let mut closed = false;
    for _ in 0..4 {
        h.step();
        closed |= h
            .output()
            .viewport_output
            .values()
            .any(|v| v.commands.contains(&egui::ViewportCommand::Close));
    }
    assert!(closed);
    assert!(h.query_all_by_label_contains("what's your role").count() > 0);
}

/// The first click after a dialog closed is taken, also when the window slept in between and
/// movement and press come in one frame.
#[test]
fn the_first_click_after_a_dialog_closed_counts() {
    for id in [AreaId::Providers, AreaId::Settings] {
        let mut h = window(Fake::default());
        open(&mut h, id);
        h.run_steps(10);
        let close = match id {
            AreaId::Providers => "Close Providers and models",
            _ => "Close Settings",
        };
        println!(
            "{:?}",
            h.query_all_by_label_contains("Close")
                .map(|n| n.accesskit_node().label())
                .collect::<Vec<_>>()
        );
        let at = h.get_by_label(close).rect().center();
        press_at(&mut h, at);
        assert_eq!(h.state().nav().overlay(), None);
        let at = h.get_by_role(Role::MultilineTextInput).rect().center();
        press_at(&mut h, at);
        assert!(
            h.get_by_role(Role::MultilineTextInput).is_focused(),
            "{id:?}"
        );
    }
}

fn press_at(h: &mut Window, at: egui::Pos2) {
    h.input_mut().events.push(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
}
