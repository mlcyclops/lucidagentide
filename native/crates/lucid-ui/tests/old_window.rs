// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What is not ported opens in the old window. The test plays the host of the web views: it takes what the window
//! asks for and answers as the page would.

mod chat_fake;

use std::sync::{Arc, Mutex};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use lucid_ui::areas::{
    AreaId, Engine, EngineCall, EngineError, EngineReply, EngineStream, NoEngine, Relaunch,
    StreamCall,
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
}

impl Engine for Turn {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.calls.lock().expect("calls").push(call.path.clone());
        if let (Some(later), "/api/chat/attach") = (&self.ends, call.path.as_str()) {
            *later.0.lock().expect("later") = Some(reply);
            return;
        }
        let body = match call.path.as_str() {
            "/api/asksage" => r#"{"ok":true,"data":{"configured":false,"only":false}}"#,
            "/api/managed" => r#"{"ok":true,"data":{"managed":false,"asksageOnly":false}}"#,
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
fn a_page_that_does_not_answer_is_not_closed_without_a_question() {
    let mut w = window();
    let id = w.trainer();
    w.click("Back to LUCID");
    w.h.run_steps(120);
    assert!(w.has("The page is not answering."), "the user is asked");
    assert!(!w.views.take_commands().contains(&Command::Close(id)));
    w.h.key_press(egui::Key::Escape);
    w.h.run_steps(3);
    assert!(!w.has("The page is not answering."), "Escape means Stay");
    assert!(w.h.query_by_label("Back to LUCID").is_some());

    w.click("Back to LUCID");
    w.h.run_steps(8);
    assert!(w.has("The page is not answering."));
    w.says(id, &leave("", "typed on a slow machine"));
    w.h.run_steps(3);
    assert!(
        w.views.take_commands().contains(&Command::Close(id)),
        "an answer that comes late still counts"
    );
    assert!(
        w.has("Added to the composer"),
        "and what it held comes along"
    );
}

#[test]
fn a_silent_page_closes_when_the_user_says_so() {
    let mut w = window();
    let id = w.trainer();
    w.click("Back to LUCID");
    w.h.run_steps(8);
    w.click("Close");
    let commands = w.views.take_commands();
    let ends = |c: &Command| matches!(c, Command::Call(_, v) if v["end"] == true);
    assert!(commands.iter().any(ends), "its requests end first");
    assert!(commands.contains(&Command::Close(id)), "{commands:?}");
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
fn a_view_that_cannot_start_takes_the_offer_away_and_the_entries_say_what_they_said() {
    let mut w = window();
    w.click("Trainer");
    let commands = w.views.take_commands();
    let [Command::Load(id, _)] = &commands[..] else {
        panic!("{commands:?}");
    };
    w.views.push(
        *id,
        Event::Failed("Showing web pages needs WebKitGTK 4.1".into()),
    );
    w.h.run_steps(4);
    assert!(
        w.h.query_by_label("Back to LUCID").is_none(),
        "no page that cannot be shown"
    );
    assert!(
        w.has("Pages of the earlier app cannot be shown here"),
        "said once, with the reason"
    );
    w.click("Trainer");
    assert!(w.has("Trainer is not in this version yet"));
    w.h.ctx.input_mut(|i| i.events.clear());
    w.h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
    w.h.run_steps(3);
    w.h.event(egui::Event::Text("Knowledge World".into()));
    w.h.run_steps(3);
    assert!(
        w.h.query_by_label("Knowledge World").is_none(),
        "Search lists no place of the old window"
    );
    let commands = w.views.take_commands();
    assert!(
        !commands.iter().any(|c| matches!(c, Command::Load(..))),
        "{commands:?}"
    );
}

#[test]
fn a_page_that_stopped_working_says_so_and_back_leads_out() {
    let mut w = window();
    let id = w.trainer();
    w.views
        .push(id, Event::Failed("The page's process ended.".into()));
    w.h.run_steps(3);
    assert!(w.has("This page stopped working") && w.has("process ended"));
    w.click("Back to LUCID");
    w.h.run_steps(2);
    assert!(w.h.query_by_label("Back to LUCID").is_none());
    w.views.take_commands();
    w.click("Trainer");
    let commands = w.views.take_commands();
    assert!(
        matches!(&commands[..], [Command::Load(..)]),
        "the next press opens it again: {commands:?}"
    );
}

#[test]
fn agent_builder_opens_fleet_without_the_old_window_and_its_place_with_it() {
    let mut h = shell(Box::new(NoEngine));
    h.get_by_label("Agent Builder").click();
    h.run_steps(3);
    let nav = h.state().nav();
    assert!(
        nav.dock() == Some(AreaId::Fleet) || nav.main() == AreaId::Fleet,
        "{nav:?}"
    );
    assert!(
        h.query_all_by_label_contains("is not in this version yet")
            .next()
            .is_none()
    );

    let mut w = window();
    w.click("Agent Builder");
    let commands = w.views.take_commands();
    let [Command::Load(_, Source::Window(page))] = &commands[..] else {
        panic!("{commands:?}");
    };
    assert_eq!(page.place, "agentBuilder");
}

#[test]
fn the_microphone_stays_off_with_the_old_window_on() {
    let w = window();
    assert!(
        w.h.query_by_label("Dictation is not part of this preview.")
            .is_some()
    );
    assert!(w.h.query_by_label("Dictate").is_none());
}

#[test]
fn f6_in_the_page_brings_the_keyboard_to_the_bar_and_escape_at_the_question_means_stay() {
    let mut w = window();
    let id = w.trainer();
    w.says(id, r#"{"__lucid":"window","window":"bar"}"#);
    assert!(w.h.get_by_label("Back to LUCID").is_focused());
    w.views.take_commands();
    w.h.key_press(egui::Key::Enter);
    w.h.run_steps(2);
    assert_eq!(
        w.calls("leave"),
        [json!(true)],
        "Enter on the bar leads back"
    );
    w.says(id, &leave("Text you typed is not saved.", ""));
    assert!(w.has("Close Trainer?"));
    assert!(
        w.h.get_by_label("Stay").is_focused(),
        "the answer that loses nothing has the keyboard"
    );
    w.h.key_press(egui::Key::Escape);
    w.h.run_steps(3);
    assert!(!w.has("Close Trainer?"), "Escape means Stay");
    assert!(w.h.query_by_label("Back to LUCID").is_some());
    assert!(!w.views.take_commands().contains(&Command::Close(id)));
}

#[test]
fn the_keyboard_returns_to_the_entry_that_opened_the_page() {
    let mut w = window();
    w.h.get_by_label("Trainer").focus();
    w.h.run_steps(2);
    w.h.key_press(egui::Key::Enter);
    w.h.run_steps(3);
    let commands = w.views.take_commands();
    let [Command::Load(id, _)] = &commands[..] else {
        panic!("{commands:?}");
    };
    w.views.push(*id, Event::Loaded);
    w.click("Back to LUCID");
    w.says(*id, &leave("", ""));
    w.h.run_steps(4);
    assert!(w.h.query_by_label("Back to LUCID").is_none());
    assert!(w.h.get_by_label("Trainer").is_focused());
}

#[test]
fn the_bar_says_when_main_waits_for_an_answer() {
    let mut w = window_with(Box::new(Turn::default()));
    let id = w.trainer();
    assert!(!w.has("Main waits for your answer"));
    w.click("Back to LUCID");
    w.says(id, &leave("", ""));
    w.h.run_steps(8);
    assert!(w.h.query_by_label("Allow once").is_some(), "its question");
    w.click("Trainer");
    assert!(w.has("Main waits for your answer"));
}

/// An engine that answers nothing.
#[derive(Debug, Clone, Default)]
struct Silent {
    calls: Arc<Mutex<Vec<String>>>,
}

impl Engine for Silent {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.calls.lock().expect("calls").push(call.path);
        reply(Err(EngineError::NotStarted));
    }

    fn is_running(&self) -> bool {
        true
    }
}

#[test]
fn the_way_back_asks_for_the_session_again_and_says_when_the_engine_stays_silent() {
    let engine = Silent::default();
    let mut w = window_with(Box::new(engine.clone()));
    let id = w.trainer();
    let asked = |e: &Silent| {
        let calls = e.calls.lock().expect("calls");
        calls.iter().filter(|c| *c == "/api/session/busy").count()
    };
    let before = asked(&engine);
    w.click("Back to LUCID");
    w.says(id, &leave("", ""));
    w.h.run_steps(8);
    assert_eq!(asked(&engine) - before, 3, "once, and twice again");
    assert!(w.has("The engine did not answer"));
}

#[test]
fn a_restart_asked_in_the_page_restarts_the_app_after_the_page_had_its_say() {
    let mut w = window();
    let id = w.trainer();
    w.says(id, r#"{"__lucid":"window","window":"relaunch"}"#);
    assert_eq!(w.calls("leave"), [json!(true)]);
    assert!(w.h.state_mut().take_relaunch().is_none());
    w.says(id, &leave("", ""));
    w.h.run_steps(3);
    assert!(matches!(
        w.h.state_mut().take_relaunch(),
        Some((Relaunch::App, _))
    ));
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
