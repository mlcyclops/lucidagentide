// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What lies on top. The close question lies over everything, whatever is open. Every other dialog
//! here lies over a floating Ask Lucid and over the Editor's drawer. A button counts as reachable
//! when the topmost layer at its middle is the dialog's and a real press there does its work.

mod chat_fake;
mod lockdown_off;

use std::sync::{Arc, Mutex};

use chat_fake::stream_over;
use egui::accesskit::Role;
use egui::{Id, Key, LayerId, Modifiers, Vec2, ViewportCommand, ViewportEvent, ViewportId};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use lucid_ui::areas::{AreaId, Engine, EngineCall, EngineReply, EngineStream, StreamCall};
use lucid_ui::shell::{MIN_SIZE, START_SIZE, Shell};

const REPORTS: &str = r#"{"ok":true,"data":[{"kind":"brief","id":"1","title":"Engineering Update","role":"security","updatedAt":1796000000000,"rel":"1-security.md"}]}"#;
const REPORT: &str = r##"{"ok":true,"data":{"kind":"brief","rel":"1-security.md","markdown":"# Engineering Update\n\nThe parser is fixed.\n"}}"##;
const PROFILE: &str = r#"{"ok":true,"data":{"path":"/work/app","isGit":false,"isEmpty":false,"hasCode":true,"stack":["node"],"hasAgentsFramework":false,"fileCount":3,"asked":false}}"#;
const WORKSPACE: &str =
    r#"{"ok":true,"data":{"current":"/work/app","name":"app","isGit":false,"recent":[]}}"#;
const CODE_REPLY: &str = "{\"type\":\"token\",\"text\":\"```ts\\nlet a = 1;\\n```\\n\"}\n{\"type\":\"done\",\"text\":\"```ts\\nlet a = 1;\\n```\\n\"}";

const SECRET: &str = r#"{"ok":true,"data":{"requests":[{"id":"req-1","requester":"Main agent","name":"OpenAI API key","kind":"apikey","purpose":"To call the API.","envName":"OPENAI_API_KEY","workspace":"app","ref":"ws:a1b2:OPENAI_API_KEY","replaces":false,"replacesLabel":null,"createdAt":1797000000000,"expiresAt":4102444800000}]}}"#;
const INCIDENTS: &str = include_str!("../../../fixtures/lucid-ui/jobs/recovery/incidents.json");
/// What waits until a test releases it, so that its dialog opens over what is open by then.
const HELD: [&str; 2] = ["/api/workspace/setup-profile", "/api/recovery/state"];

/// Answers what the dialogs below ask.
#[derive(Clone, Default)]
struct Fake {
    held: Arc<Mutex<Vec<(String, EngineReply)>>>,
    /// The agent's request for a secret, once there is one.
    secret: Arc<Mutex<bool>>,
}

impl std::fmt::Debug for Fake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Fake")
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        // This window can have full auto, and has not read its risk note yet.
        if call.path == "/api/modes" {
            let modes = r#"{"ok":true,"data":{"ui":"agent","fullAuto":{"allowed":true,"accepted":false,"guests":true}}}"#;
            return reply(Ok(modes.to_owned()));
        }
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        let body = match call.path.as_str() {
            "/api/chat" => CODE_REPLY,
            "/api/reports" => REPORTS,
            "/api/report?kind=brief&rel=1-security.md" => REPORT,
            "/api/workspace" => WORKSPACE,
            path if HELD.contains(&path) => {
                return self
                    .held
                    .lock()
                    .expect("lock")
                    .push((call.path.clone(), reply));
            }
            "/api/secret/pending" if *self.secret.lock().expect("lock") => SECRET,
            "/api/sessions/transfer" => {
                r#"{"ok":true,"data":{"project":"lucid","sessions":3,"lanes":[]}}"#
            }
            _ => r#"{"ok":true}"#,
        };
        reply(Ok(body.to_owned()));
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        stream_over(self, call)
    }

    fn is_running(&self) -> bool {
        true
    }
}

struct Window {
    h: Harness<'static, Shell>,
    engine: Fake,
}

impl Window {
    fn new(size: [f32; 2]) -> Self {
        let engine = Fake::default();
        let h = Harness::builder()
            .with_size(Vec2::from(size))
            .build_ui_state(
                |ui, shell: &mut Shell| shell.ui(ui),
                Shell::new(Box::new(engine.clone())),
            );
        let mut w = Self { h, engine };
        w.h.run_steps(8);
        w
    }

    /// The pointer goes there first, as a user's does: a toolbar shows only under it.
    fn press_at(&mut self, at: egui::Pos2) {
        self.h.event(egui::Event::PointerMoved(at));
        self.h.run_steps(3);
        for pressed in [true, false] {
            self.h.event(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
            self.h.step();
        }
        self.h.run_steps(8);
    }

    fn click(&mut self, label: &str) {
        let at = self
            .h
            .query_all_by_label(label)
            .next()
            .unwrap_or_else(|| panic!("no {label}"))
            .rect()
            .center();
        self.press_at(at);
    }

    fn type_in_box(&mut self, text: &str) {
        self.h
            .get_by_role_and_label(Role::MultilineTextInput, "Message the agent")
            .focus();
        self.h.run_steps(3);
        self.h.event(egui::Event::Text(text.to_owned()));
        self.h.run_steps(3);
        self.h.key_press(Key::Enter);
        self.h.run_steps(8);
    }

    fn ask_lucid(&mut self) {
        self.h
            .key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::L);
        self.h.run_steps(6);
    }

    /// The Editor's drawer, opened from a code block as the user does.
    fn editor(&mut self) {
        self.type_in_box("greet");
        // A press near its left end: at the smallest window the chat column cuts the button off.
        let button = self.h.get_by_label("View in IDE").rect();
        self.press_at(egui::pos2(button.left() + 16.0, button.center().y));
        assert!(self.h.query_by_label("Close (Esc)").is_some(), "no Editor");
    }

    /// The layer on top at the middle of the first button called `label`, and the top dialog's.
    fn layers(&self, label: &str) -> (Option<LayerId>, Option<LayerId>) {
        let button = self
            .h
            .query_all_by_role_and_label(Role::Button, label)
            .next()
            .unwrap_or_else(|| panic!("no {label}"));
        let at = button.rect().center();
        (
            self.h.ctx.layer_id_at(at),
            self.h.ctx.memory(egui::Memory::top_modal_layer),
        )
    }

    /// The button is on top where it stands, and a press there ends its dialog.
    fn press_first(&mut self, label: &str, at: &str) {
        let (there, dialog) = self.layers(label);
        assert!(dialog.is_some(), "{at}: no dialog is up");
        assert_eq!(there, dialog, "{at}: {label} is covered");
        self.click(label);
        let after = self.h.ctx.memory(egui::Memory::top_modal_layer);
        assert_ne!(after, dialog, "{at}: the press did nothing");
    }

    fn close(&mut self) {
        self.h
            .input_mut()
            .viewports
            .entry(ViewportId::ROOT)
            .or_default()
            .events
            .push(ViewportEvent::Close);
        self.h.run_steps(8);
    }

    fn sent(&self, command: &ViewportCommand) -> bool {
        self.h
            .output()
            .viewport_output
            .get(&ViewportId::ROOT)
            .is_some_and(|v| v.commands.contains(command))
    }
}

type Opener = fn(&mut Window);

fn nothing(_: &mut Window) {}

fn agents_work(w: &mut Window) {
    w.h.state_mut().set_working_agents(1);
}

fn close_window(w: &mut Window) {
    w.close();
}

fn about(w: &mut Window) {
    w.click("About");
}

fn goal_form(w: &mut Window) {
    w.type_in_box("/goal");
}

fn export_history(w: &mut Window) {
    // Ask Lucid docked in a narrow window has put the sessions panel away.
    if w.h
        .query_by_label("Export or import session history")
        .is_none()
    {
        w.click("Sessions panel");
    }
    w.click("Export or import session history");
    w.click("Export history\u{2026}");
}

/// Opens a folder from Settings as a user does; the engine's word about it is held back, so that
/// the offer comes only when [`repository_setup`] releases it, over whatever is open by then.
fn open_folder(w: &mut Window) {
    let before = w.h.state().nav();
    let settings = before.open(AreaId::Settings);
    w.h.state_mut().set_nav(settings);
    w.h.run_steps(8);
    for label in ["Workspace & profile", "Workspace"] {
        w.h.get_by_label(label).click();
        w.h.run_steps(8);
    }
    let path = |h: &mut Harness<'static, Shell>| {
        h.get_by_role_and_label(Role::TextInput, "Folder path")
            .focus();
        h.run_steps(2);
    };
    path(&mut w.h);
    w.h.get_by_role_and_label(Role::TextInput, "Folder path")
        .type_text("/work/app");
    w.h.run_steps(2);
    w.h.get_by_label("Open").scroll_to_me();
    w.h.run_steps(8);
    w.h.get_by_label("Open").click();
    w.h.run_steps(8);
    w.h.state_mut().set_nav(before);
    w.h.run_steps(8);
}

/// Gives every held call of `path` the answer `body`.
fn release(w: &mut Window, path: &str, body: &str) {
    let mut held = w.engine.held.lock().expect("lock");
    let due: Vec<_> = held.extract_if(.., |(p, _)| p == path).collect();
    drop(held);
    assert!(!due.is_empty(), "{path} was not asked");
    for (_, reply) in due {
        reply(Ok(body.to_owned()));
    }
    w.h.run_steps(12);
}

fn repository_setup(w: &mut Window) {
    release(w, "/api/workspace/setup-profile", PROFILE);
}

/// The notice of an unseen incident after the start, and its "Submit report".
fn incident_report(w: &mut Window) {
    let golden: serde_json::Value = serde_json::from_str(INCIDENTS).expect("json");
    let view = golden["kinds"]["agent-child-failed"]["view"].clone();
    let state = serde_json::json!({ "ok": true, "data":
        { "previous": null, "currentSessionId": null, "incidents": [view] } });
    release(w, "/api/recovery/state", &state.to_string());
    // By its accessible action: the notice lies under what is open.
    w.h.get_by_label("Submit report").click_accesskit();
    w.h.run_steps(8);
}

/// The agent asks for a secret; the window asks the engine for such requests now and then.
fn secret_request(w: &mut Window) {
    *w.engine.secret.lock().expect("lock") = true;
    for _ in 0..80 {
        w.h.run_steps(4);
        if w.h.query_by_label("Cancel").is_some() {
            break;
        }
    }
}

fn report_viewer(w: &mut Window) {
    let nav = w.h.state().nav().open(AreaId::Reports);
    w.h.state_mut().set_nav(nav);
    w.h.run_steps(8);
    // By its accessible action: Ask Lucid and the Editor cover the row at this size.
    w.h.get_by_label_contains("Engineering Update")
        .click_accesskit();
    w.h.run_steps(8);
}

/// The close question lies over whatever is open: "Stay" and "Close anyway" take a press where
/// they stand, and the window closes.
#[test]
fn the_close_question_lies_over_everything() {
    let open: [(&str, [f32; 2], &[Opener]); 6] = [
        ("a report", MIN_SIZE, &[report_viewer]),
        (
            "repository setup",
            MIN_SIZE,
            &[open_folder, repository_setup],
        ),
        ("the Editor", MIN_SIZE, &[Window::editor]),
        (
            "Ask Lucid floating",
            MIN_SIZE,
            &[Window::ask_lucid, |w| w.click("Float")],
        ),
        (
            "Ask Lucid docked",
            MIN_SIZE,
            &[Window::ask_lucid, |w| w.click("Dock right")],
        ),
        (
            "Ask Lucid and the Editor",
            START_SIZE,
            &[Window::editor, Window::ask_lucid],
        ),
    ];
    let own = Some(LayerId::new(
        egui::Order::Debug,
        Id::unique("lucid-close-guard"),
    ));
    for (name, size, steps) in open {
        let mut w = Window::new(size);
        for step in steps {
            step(&mut w);
        }
        w.h.state_mut().set_working_agents(1);
        for button in ["Stay", "Close anyway"] {
            w.close();
            for seen in ["Stay", "Close anyway"] {
                assert_eq!(w.layers(seen).0, own, "{name}: {seen} is covered");
            }
            w.h.get_by_label(button).click();
            w.h.step();
            assert_eq!(
                w.sent(&ViewportCommand::Close),
                button == "Close anyway",
                "{name}: {button}"
            );
            w.h.run_steps(8);
            assert!(w.h.query_by_label(button).is_none(), "{name}: {button}");
        }
    }
}

/// Each dialog, opened over Ask Lucid and over the Editor, takes a press on its first button.
#[test]
fn every_other_dialog_lies_over_ask_lucid_and_the_editor() {
    // Name, what has to happen first, what opens it, and its first button.
    let dialogs: [(&str, Opener, Opener, &str); 8] = [
        ("close question", agents_work, close_window, "Stay"),
        ("incident report", nothing, incident_report, "Not now"),
        ("secret request", nothing, secret_request, "Cancel"),
        ("About", nothing, about, "Close"),
        ("goal form", nothing, goal_form, "Cancel"),
        ("export history", nothing, export_history, "Cancel"),
        ("repository setup", open_folder, repository_setup, "Not now"),
        ("report viewer", nothing, report_viewer, "Close"),
    ];
    let under: [(&str, Opener); 2] = [
        ("Ask Lucid", Window::ask_lucid),
        ("the Editor", Window::editor),
    ];
    let mut failed = Vec::new();
    for (name, first, dialog, button) in dialogs {
        for (below, open) in under {
            let at = format!("{name} over {below}");
            let tried = std::panic::catch_unwind(|| {
                let mut w = Window::new(MIN_SIZE);
                first(&mut w);
                open(&mut w);
                dialog(&mut w);
                w.press_first(button, &at);
            });
            if tried.is_err() {
                failed.push(at.clone());
            }
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

/// The close question lies over the full-auto risk note; Escape closes what is on top first.
#[test]
fn the_close_question_lies_over_the_risk_note_and_escape_takes_it_first() {
    let mut w = Window::new(START_SIZE);
    agents_work(&mut w);
    let badge =
        w.h.get_all_by_label_contains("Model: ")
            .next()
            .expect("badge");
    badge.click_accesskit();
    w.h.run_steps(8);
    w.h.get_by_role_and_label(Role::RadioButton, "Agent")
        .click();
    w.h.run_steps(8);
    w.h.get_by_label_contains("Full auto: ").click();
    w.h.run_steps(8);
    let note = "Enable full auto-mode?";
    assert!(
        w.h.query_all_by_label_contains(note).next().is_some(),
        "the note is open"
    );
    w.close();
    let (there, dialog) = w.layers("Stay");
    assert_eq!(there, dialog, "Stay is covered");
    w.h.key_press(Key::Escape);
    w.h.run_steps(8);
    assert!(
        w.h.query_by_label("Close LUCID?").is_none(),
        "the question went"
    );
    assert!(
        w.h.query_all_by_label_contains(note).next().is_some(),
        "the note stays"
    );
    w.h.key_press(Key::Escape);
    w.h.run_steps(8);
    assert!(w.h.query_all_by_label_contains(note).next().is_none());
}
