// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What is not ported opens in the old window. The test plays the host of the web views: it takes what the window
//! asks for and answers as the page would.

mod chat_fake;

use std::sync::{Arc, Mutex};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use lucid_ui::areas::{
    AreaId, Engine, EngineCall, EngineError, EngineReply, EngineStream, NoEngine, StreamCall,
};
use lucid_ui::old_window::OldWindows;
use lucid_ui::shell::Shell;
use lucid_webview::message;
use lucid_webview::views::{Command, Event, Source, ViewId, Views};
use lucid_webview::window::OldWindow;
use serde_json::{Value, json};

type Asked = Arc<Mutex<Vec<(String, Value)>>>;

struct Window {
    h: Harness<'static, Shell>,
    views: Views,
    asked: Asked,
}

/// One installed plugin that starts.
#[derive(Debug)]
struct Plugins;

impl Engine for Plugins {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        macro_rules! file {
            ($f:literal) => {
                Ok(include_str!(concat!(
                    "../../../fixtures/lucid-ui/skills_plugins/installed/",
                    $f
                ))
                .to_owned())
            };
        }
        reply(match call.path.as_str() {
            "/api/plugins" => file!("list.json"),
            "/api/plugins/health" => file!("health_ok.json"),
            "/api/plugins/start" => file!("start_ok.json"),
            _ => Err(EngineError::NotStarted),
        });
    }

    fn is_running(&self) -> bool {
        true
    }
}

/// The answer to the turn's stream, kept until the test gives it.
#[derive(Clone, Default)]
struct Later(Arc<Mutex<Option<EngineReply>>>);

impl std::fmt::Debug for Later {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Later")
    }
}
/// An engine on session `s1` with a turn of the old window that still runs and asks.
#[derive(Debug, Clone, Default)]
struct Turn {
    calls: Arc<Mutex<Vec<String>>>,
    /// The question was answered in another window: the stream says so after it.
    answered: bool,
    /// The stream answers only when the test ends the turn.
    ends: Option<Later>,
    /// CUI lockdown is on, so the session has a mode.
    cui: bool,
}

impl Engine for Turn {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.calls.lock().expect("calls").push(call.path.clone());
        if let (Some(later), "/api/chat/attach") = (&self.ends, call.path.as_str()) {
            *later.0.lock().expect("later") = Some(reply);
            return;
        }
        let body = match call.path.as_str() {
            "/api/asksage" if self.cui => r#"{"ok":true,"data":{"configured":true,"only":true}}"#,
            "/api/asksage" => r#"{"ok":true,"data":{"configured":false,"only":false}}"#,
            "/api/managed" => r#"{"ok":true,"data":{"managed":false,"asksageOnly":false}}"#,
            "/api/session-mode" => r#"{"ok":true,"data":{"id":"s1","mode":"cui"}}"#,
            "/api/session/busy" => r#"{"ok":true,"data":{"busy":"a turn runs","sessionId":"s1"}}"#,
            "/api/session?id=s1&limit=400" => {
                r#"{"ok":true,"data":{"messages":[{"role":"user","text":"said in the old window"},{"role":"assistant","text":"answered there"},{"role":"user","text":"go three"}],"total":3}}"#
            }
            "/api/chat/status" => r#"{"data":{"turnId":"t9","running":true,"sessionId":"s1"}}"#,
            "/api/chat/attach" if self.answered => concat!(
                r#"{"type":"turn-snapshot","snapshot":{"turnId":"t9","requestId":"r9","status":"running","prompt":"go three","text":"Before the question. ","pending":[]}}"#,
                "\n",
                r#"{"type":"permission","id":"p9","tool":"bash","detail":"sudo true","exec":true,"options":[{"optionId":"exec:allow-once","name":"Allow once","kind":"allow_once"},{"optionId":"exec:deny","name":"Deny","kind":"reject_once"}]}"#,
                "\n",
                r#"{"type":"permission-resolved","id":"p9"}"#,
                "\n",
            ),
            "/api/chat/attach" => concat!(
                r#"{"type":"turn-snapshot","snapshot":{"turnId":"t9","requestId":"r9","status":"running","prompt":"go three","text":"Before the question. ","pending":[]}}"#,
                "\n",
                r#"{"type":"permission","id":"p9","tool":"bash","detail":"sudo true","exec":true,"options":[{"optionId":"exec:allow-once","name":"Allow once","kind":"allow_once"},{"optionId":"exec:deny","name":"Deny","kind":"reject_once"}]}"#,
                "\n",
            ),
            _ => return reply(Err(EngineError::NotStarted)),
        };
        reply(Ok(body.to_owned()));
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        chat_fake::stream_over(self, call)
    }
}

fn shell(engine: Box<dyn Engine>) -> Harness<'static, Shell> {
    let mut h = Harness::builder()
        .with_size(egui::vec2(1320.0, 860.0))
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), Shell::new(engine));
    h.run_steps(3);
    h
}

fn window() -> Window {
    window_with(Box::new(NoEngine))
}

fn window_with(engine: Box<dyn Engine>) -> Window {
    let mut h = shell(engine);
    let (views, asked) = (Views::default(), Asked::default());
    let heard = Arc::clone(&asked);
    OldWindows {
        views: views.clone(),
        open: Arc::new(|place| {
            Some(Source::Window(Box::new(OldWindow {
                engine: "http://127.0.0.1:1".into(),
                token: "t".into(),
                ticket: "k".into(),
                place: place.into(),
                calls: Vec::new(),
                store: "s".into(),
            })))
        }),
        answer: Arc::new(move |name, arg, reply| {
            heard.lock().expect("asked").push((name.to_owned(), arg));
            reply(json!("/picked"));
        }),
        without: &[AreaId::Creator, AreaId::Design],
    }
    .install(&h.ctx);
    h.run_steps(2);
    Window { h, views, asked }
}

impl Window {
    fn click(&mut self, label: &str) {
        self.h.get_by_label(label).click();
        self.h.run_steps(3);
    }

    fn has(&self, text: &str) -> bool {
        self.h.query_all_by_label_contains(text).next().is_some()
    }

    fn says(&mut self, id: ViewId, body: &str) {
        self.views
            .push(id, Event::Message(message::parse(body).expect("a message")));
        self.h.run_steps(3);
    }

    /// Opens the Trainer from the rail; its page has loaded.
    fn trainer(&mut self) -> ViewId {
        self.click("Trainer");
        let commands = self.views.take_commands();
        let [Command::Load(id, Source::Window(w))] = &commands[..] else {
            panic!("{commands:?}");
        };
        assert_eq!(w.place, "trainer", "the place of the entry");
        self.views.push(*id, Event::Loaded);
        self.h.run_steps(3);
        *id
    }

    fn calls(&self, key: &str) -> Vec<Value> {
        let calls = self
            .views
            .take_commands()
            .into_iter()
            .filter_map(|c| match c {
                Command::Call(_, call) => call.get(key).cloned(),
                _ => None,
            });
        calls.collect()
    }
}

/// The page's own message, as the host passes it on.
fn leave(lost: &str, draft: &str) -> String {
    json!({ "__lucid": "leave", "leave": { "lost": lost, "draft": draft } }).to_string()
}

#[test]
fn without_the_old_window_an_entry_says_that_it_is_missing() {
    let mut h = shell(Box::new(NoEngine));
    h.get_by_label("Trainer").click();
    h.run_steps(3);
    assert!(
        h.query_all_by_label_contains("Trainer is not in this version yet")
            .next()
            .is_some()
    );
    assert!(
        h.query_by_label("Back to LUCID").is_none(),
        "nothing opened"
    );
}

#[test]
fn an_entry_opens_its_place_and_back_leads_to_the_conversation_with_the_unsent_prompt() {
    let mut w = window();
    assert_eq!(
        w.views.take_commands(),
        [],
        "nothing starts before an entry is used"
    );
    let id = w.trainer();
    assert!(w.views.take_shown(), "the page is kept while it shows");
    w.click("Back to LUCID");
    assert_eq!(w.calls("leave"), [json!(true)]);
    w.says(id, &leave("", "half a prompt"));
    assert!(w.views.take_commands().contains(&Command::Close(id)));
    assert!(w.h.query_by_label("Back to LUCID").is_none());
    w.h.run_steps(3);
    assert!(w.has("Added to the composer"));
}

#[test]
fn what_would_be_lost_is_asked_about_first() {
    let mut w = window();
    let id = w.trainer();
    w.click("Back to LUCID");
    w.says(id, &leave("Text you typed is not saved.", ""));
    assert!(w.has("Close Trainer?") && w.has("Text you typed is not saved."));
    w.click("Stay");
    assert!(!w.has("Close Trainer?"));
    assert!(!w.views.take_commands().contains(&Command::Close(id)));

    w.click("Back to LUCID");
    w.says(id, &leave("Text you typed is not saved.", ""));
    w.click("Close anyway");
    assert_eq!(w.calls("end"), [json!(true)], "its requests end first");
    w.h.run_steps(60);
    assert!(w.h.query_by_label("Back to LUCID").is_none());
}

#[test]
fn a_page_that_does_not_answer_closes_anyway() {
    let mut w = window();
    w.trainer();
    w.click("Back to LUCID");
    w.h.run_steps(120);
    assert!(w.h.query_by_label("Back to LUCID").is_none());
}

#[test]
fn a_call_of_the_page_is_answered_under_its_number() {
    let mut w = window();
    let id = w.trainer();
    w.says(
        id,
        r#"{"__lucid":"call","call":7,"name":"pickFile","arg":{"title":"x"}}"#,
    );
    assert_eq!(
        *w.asked.lock().expect("asked"),
        [("pickFile".to_owned(), json!({ "title": "x" }))]
    );
    assert_eq!(w.calls("answer"), [json!([7, "/picked"])]);
}

#[test]
fn a_saved_file_is_named_in_the_bar_and_nothing_lies_over_the_page() {
    let mut w = window();
    let id = w.trainer();
    w.says(
        id,
        r#"{"__lucid":"downloaded","path":"/home/a/Downloads/x.webm","ok":true}"#,
    );
    assert!(w.has("Saved: /home/a/Downloads/x.webm"));
    w.h.state_mut()
        .show_notice("Some helper programs are still running", "omp");
    w.h.run_steps(3);
    assert!(!w.has("helper programs"));
    w.click("Back to LUCID");
    w.says(id, &leave("", ""));
    assert!(w.has("helper programs"));
}

#[test]
fn an_area_that_is_not_ported_opens_there_too_and_another_place_uses_the_same_window() {
    let mut w = window();
    let nav = w.h.state().nav().open(AreaId::Settings);
    w.h.state_mut().set_nav(nav);
    let id = w.trainer();
    assert_eq!(
        w.h.state().nav().overlay(),
        None,
        "nothing lies over the page"
    );
    w.h.ctx.input_mut(|i| i.events.clear());
    w.h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
    w.h.run_steps(3);
    w.h.event(egui::Event::Text("Knowledge World".into()));
    w.h.run_steps(3);
    w.h.key_press(egui::Key::Enter);
    w.h.run_steps(4);
    let commands = w.views.take_commands();
    assert!(!commands.contains(&Command::Close(id)), "{commands:?}");
    assert!(
        commands
            .iter()
            .any(|c| matches!(c, Command::Call(_, v) if v["open"] == "world")),
        "{commands:?}"
    );
    assert!(w.has("Knowledge World"));
}

#[test]
fn a_view_that_cannot_start_says_why_and_closes() {
    let mut w = window();
    let id = w.trainer();
    w.views.push(
        id,
        Event::Failed("Showing web pages needs WebKitGTK 4.1".into()),
    );
    w.h.run_steps(3);
    assert!(w.has("needs WebKitGTK 4.1"));
    w.click("Back to LUCID");
    w.h.run_steps(2);
    assert!(w.h.query_by_label("Back to LUCID").is_none());
}

#[test]
fn open_on_an_installed_plugin_shows_its_tab() {
    let mut w = window_with(Box::new(Plugins));
    let nav = w.h.state().nav().open(AreaId::SkillsPlugins);
    w.h.state_mut().set_nav(nav);
    w.h.run_steps(3);
    // The rail has a button of the same name; the tab is drawn after it.
    w.h.get_all_by_label("Plugins")
        .last()
        .expect("the tab")
        .click();
    w.h.run_steps(3);
    w.click("Installed");
    w.click("Open Pathfinder");
    let commands = w.views.take_commands();
    let [Command::Load(_, Source::Window(page))] = &commands[..] else {
        panic!("{commands:?}");
    };
    assert_eq!(page.place, "plugin/pathfinder");
}

#[test]
fn prompts_that_waited_in_the_old_window_come_along() {
    let mut w = window();
    let id = w.trainer();
    w.click("Back to LUCID");
    let said = json!({ "__lucid": "leave", "leave": {
        "lost": "", "draft": "not sent yet",
        "staged": [
            { "text": "then this", "pictures": [], "files": [] },
            { "text": "and that", "pictures": [{ "dataUrl": "data:image/png;base64,iVBORw0KGgo=", "name": "shot.png" }], "files": [] },
        ],
    } });
    w.says(id, &said.to_string());
    w.h.run_steps(4);
    assert!(!w.has("Back to LUCID"), "the window closed");
    assert!(w.has("then this") && w.has("and that"), "both wait here");
    assert_eq!(w.h.query_all_by_label("Remove staged prompt").count(), 2);
    assert!(w.has("2 staged prompts came along"));
    assert!(
        w.h.query_all_by_value("not sent yet").next().is_some(),
        "and the text of the message box"
    );
}

#[test]
fn a_turn_the_old_window_started_is_followed_here_with_its_question() {
    let engine = Turn::default();
    let mut w = window_with(Box::new(engine.clone()));
    let id = w.trainer();
    w.click("Back to LUCID");
    w.says(id, &leave("", ""));
    w.h.run_steps(8);
    let calls = engine.calls.lock().expect("calls").clone();
    let asked = |path: &str| calls.iter().filter(|c| *c == path).count();
    assert_eq!(asked("/api/session?id=s1&limit=400"), 1, "its messages");
    assert_eq!(asked("/api/chat/attach"), 1, "its turn");
    assert!(!calls.iter().any(|c| c == "/api/chat"), "nothing is sent");
    for text in ["said in the old window", "go three", "Before the question."] {
        assert!(w.has(text), "{text}");
    }
    assert!(w.h.query_by_label("Allow once").is_some(), "its question");
    assert!(w.h.query_by_label("Stop").is_some(), "and Stop");
}

#[test]
fn a_question_answered_in_the_other_window_leaves_the_conversation() {
    let engine = Turn {
        answered: true,
        ..Turn::default()
    };
    let mut w = window_with(Box::new(engine));
    let id = w.trainer();
    w.click("Back to LUCID");
    w.says(id, &leave("", ""));
    w.h.run_steps(8);
    assert!(w.has("Before the question."), "the turn is followed");
    assert!(
        w.h.query_by_label("Allow once").is_none(),
        "the card of the answered question is gone"
    );
    assert!(w.h.query_by_label("Stop").is_some(), "the turn goes on");
}

#[test]
fn a_prompt_that_came_along_starts_when_the_turn_it_waited_for_ends() {
    let later = Later::default();
    let engine = Turn {
        ends: Some(later.clone()),
        ..Turn::default()
    };
    let mut w = window_with(Box::new(engine.clone()));
    let id = w.trainer();
    w.click("Back to LUCID");
    let said = json!({ "__lucid": "leave", "leave": {
        "lost": "", "draft": "",
        "staged": [{ "text": "then this", "pictures": [], "files": [] }],
    } });
    w.says(id, &said.to_string());
    w.h.run_steps(8);
    assert!(w.h.query_by_label("Stop").is_some(), "the turn runs here");
    let end = later.0.lock().expect("later").take().expect("its stream");
    end(Ok(concat!(
        r#"{"type":"turn-snapshot","snapshot":{"turnId":"t9","requestId":"r9","status":"running","prompt":"go three","text":"Before the question. ","pending":[]}}"#,
        "\n",
        r#"{"type":"done","text":"After the question."}"#,
        "\n",
    )
    .to_owned()));
    w.h.run_steps(8);
    assert!(w.has("After the question."), "the turn ended here");
    let calls = engine.calls.lock().expect("calls").clone();
    assert_eq!(
        calls.iter().filter(|c| *c == "/api/chat").count(),
        1,
        "the staged prompt was sent, once: {calls:?}"
    );
    assert!(
        w.h.query_by_label("Send now").is_none(),
        "and it does not wait for a press"
    );
}

#[test]
fn the_whole_shell_hears_that_the_session_opened_again() {
    let engine = Turn {
        cui: true,
        ..Turn::default()
    };
    let mut w = window_with(Box::new(engine.clone()));
    w.click("OK - I Agree");
    let id = w.trainer();
    w.click("Back to LUCID");
    let mode = || {
        let calls = engine.calls.lock().expect("calls");
        calls.iter().filter(|c| *c == "/api/session-mode").count()
    };
    let before = mode();
    w.says(id, &leave("", ""));
    w.h.run_steps(8);
    assert!(
        mode() > before,
        "the CUI or Search mode of the opened session is read again"
    );
}

/// An engine whose first reads answer only when the test says so.
#[derive(Clone, Default)]
struct HeldBoot(Arc<Mutex<Vec<(String, EngineReply)>>>);

impl std::fmt::Debug for HeldBoot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HeldBoot")
    }
}

impl Engine for HeldBoot {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        match call.path.as_str() {
            "/api/build-info" | "/api/settings" | "/api/auth" => {
                self.0.lock().expect("held").push((call.path, reply));
            }
            _ => reply(Err(EngineError::NotStarted)),
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

/// The settings answer while the old window lies over the message box: what was typed before the window showed
/// waits for the box.
#[test]
fn what_waits_for_the_message_box_is_still_there_after_the_old_window() {
    let engine = HeldBoot::default();
    let mut w = window_with(Box::new(engine.clone()));
    w.h.state_mut()
        .type_ahead(vec![egui::Event::Text("typed early".to_owned())]);
    w.h.run_steps(3);
    let id = w.trainer();
    for (path, reply) in engine.0.lock().expect("held").drain(..) {
        let data = match path.as_str() {
            "/api/build-info" => json!({ "version": "1.0.0" }),
            "/api/settings" => json!({ "whatsNewSeen": "1.0.0", "role": "developer" }),
            _ => json!({}),
        };
        reply(Ok(json!({ "ok": true, "data": data }).to_string()));
    }
    w.h.run_steps(8);
    w.click("Back to LUCID");
    w.says(id, &leave("", ""));
    w.h.run_steps(8);
    let value =
        w.h.get_by_role(egui::accesskit::Role::MultilineTextInput)
            .accesskit_node()
            .value();
    assert_eq!(value.as_deref(), Some("typed early"));
}

/// An engine that has a folder and a model, and names no session.
#[derive(Debug, Clone, Default)]
struct Folder(Arc<Mutex<Vec<String>>>);

impl Engine for Folder {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.0.lock().expect("calls").push(call.path.clone());
        let body = match call.path.as_str() {
            "/api/workspace" => r#"{"ok":true,"data":{"current":"/w","name":"w","isGit":true}}"#,
            "/api/session/busy" => r#"{"ok":true,"data":{"busy":null,"sessionId":null}}"#,
            "/api/config" => {
                r#"{"ok":true,"data":[{"id":"model","currentValue":"p/one","options":[{"value":"p/one","name":"One"}]}]}"#
            }
            _ => return reply(Err(EngineError::NotStarted)),
        };
        reply(Ok(body.to_owned()));
    }

    fn is_running(&self) -> bool {
        true
    }
}

/// The old window can open another folder or pick another model, and no event of this window says so.
#[test]
fn the_folder_the_session_and_the_model_are_read_again_after_the_old_window() {
    let engine = Folder::default();
    let mut w = window_with(Box::new(engine.clone()));
    w.h.run_steps(8);
    let id = w.trainer();
    w.click("Back to LUCID");
    engine.0.lock().expect("calls").clear();
    w.says(id, &leave("", ""));
    w.h.run_steps(4);
    let calls = engine.0.lock().expect("calls").clone();
    for path in ["/api/workspace", "/api/session/busy", "/api/config"] {
        assert!(calls.iter().any(|c| c == path), "{path}: {calls:?}");
    }
}
