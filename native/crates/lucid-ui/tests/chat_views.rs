// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The chat views driven through real input: the staged-prompt stack (stage, Update, remove, Send
//! now, Stop holds, auto-fire, the Stop guard, the context menu and Steer), and a settled tool-using
//! turn (sections, chips, step window and fold, failed-tool badge, judgment window, tool image
//! Download, delegation card with polled runs). Snapshot evidence in both themes, wide and narrow,
//! with a clean box audit.

mod chat_fake;
mod lockdown_off;

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::{Arc, Mutex};

use chat_fake::stream_over;
use egui::accesskit::Role;
use egui::{Key, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::chat::ChatArea;
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, EngineStream, Requests, StreamCall,
};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
const TURN: &str = include_str!("../../../fixtures/lucid-ui/chat/views_turn.ndjson");
const RUNS: &str = include_str!("../../../fixtures/lucid-ui/chat/views_runs.ndjson");
const SLOW: &str = include_str!("../../../fixtures/lucid-ui/chat/views_slow.ndjson");
const CHIPS: &str = include_str!("../../../fixtures/lucid-ui/chat/views_chips.ndjson");
const STEPS: &str = include_str!("../../../fixtures/lucid-ui/chat/views_steps.ndjson");

/// Answers by path: `/api/chat` with `chat` (or holds it when `None`), any other path with the
/// next queued body for it; a path with nothing queued fails.
#[derive(Default, Clone)]
struct RouteEngine {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    chat: Option<&'static str>,
    routes: Arc<Mutex<HashMap<&'static str, VecDeque<&'static str>>>>,
    held: Arc<Mutex<Vec<EngineReply>>>,
    needed: Arc<Mutex<usize>>,
}

impl fmt::Debug for RouteEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RouteEngine").finish_non_exhaustive()
    }
}

impl RouteEngine {
    fn new(chat: Option<&'static str>) -> Self {
        Self {
            chat,
            ..Self::default()
        }
    }

    fn route(self, path: &'static str, body: &'static str) -> Self {
        self.routes
            .lock()
            .expect("routes")
            .entry(path)
            .or_default()
            .push_back(body);
        self
    }

    fn paths(&self) -> Vec<String> {
        self.calls
            .lock()
            .expect("calls")
            .iter()
            .map(|c| c.path.clone())
            .collect()
    }

    fn body(&self, i: usize) -> serde_json::Value {
        let calls = self.calls.lock().expect("calls");
        serde_json::from_str(calls[i].body.as_deref().unwrap_or("{}")).expect("JSON body")
    }

    fn take_held(&self) -> Vec<EngineReply> {
        std::mem::take(&mut *self.held.lock().expect("held"))
    }
}

impl Engine for RouteEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        let path = call.path.clone();
        // The composer's attachment policy fetch is not what these tests count; it answers
        // enabled, as shipped, so the evidence shows the "+".
        if path == "/api/attachments/policy" {
            reply(Ok(r#"{"ok":true,"data":{"enabled":true,"files":10,"bytes":26214400,"retentionDays":7}}"#.to_owned()));
            return;
        }
        // Nor is the word that omp will be needed; `needed` counts it.
        if path == "/api/needed" {
            *self.needed.lock().expect("needed") += 1;
            return;
        }
        // Nor is the profile, asked once for the name that signs the user's messages, or the
        // voice settings (tests/chat_voice.rs covers them).
        if path == "/api/settings" || path == "/api/voice-settings" {
            reply(Err(EngineError::NotStarted));
            return;
        }
        self.calls.lock().expect("calls").push(call);
        if path == "/api/chat" {
            match self.chat {
                Some(b) => reply(Ok(b.to_owned())),
                None => self.held.lock().expect("held").push(reply),
            }
            return;
        }
        let next = self
            .routes
            .lock()
            .expect("routes")
            .get_mut(path.as_str())
            .and_then(VecDeque::pop_front);
        match next {
            Some(b) => reply(Ok(b.to_owned())),
            None => {
                if path == "/api/chat/cancel" || path == "/api/interject" {
                    self.held.lock().expect("held").push(reply);
                } else {
                    reply(Err(EngineError::Failed(format!("no route {path}"))));
                }
            }
        }
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        stream_over(self, call)
    }
}

struct Direct {
    area: ChatArea,
    requests: Requests,
    engine: RouteEngine,
}

fn direct(engine: RouteEngine, step_dt: f32) -> Harness<'static, Direct> {
    let state = Direct {
        area: ChatArea::default(),
        requests: Requests::default(),
        engine,
    };
    let mut h = Harness::builder()
        .with_size(WIDE)
        .with_step_dt(step_dt)
        .build_ui_state(
            |ui, s: &mut Direct| {
                let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
                s.area.composer_ui(ui, &ctx);
                s.area.ui(ui, &ctx);
            },
            state,
        );
    h.run();
    h
}

fn type_enter<S>(h: &mut Harness<'static, S>, text: &str) {
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    h.get_by_role(Role::MultilineTextInput).type_text(text);
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

/// Enter while a turn runs, then "Queue for next turn" on the chooser.
fn queue<S>(h: &mut Harness<'static, S>, text: &str) {
    type_enter(h, text);
    choose_queue(h);
}

fn choose_queue<S>(h: &mut Harness<'static, S>) {
    h.get_by_label("Queue for next turn").click();
    h.run();
}

fn staged(h: &Harness<'static, Direct>) -> Vec<String> {
    h.state()
        .area
        .staged()
        .iter()
        .map(|q| q.text.clone())
        .collect()
}

fn field(h: &Harness<'static, Direct>) -> String {
    h.get_by_role(Role::MultilineTextInput)
        .value()
        .unwrap_or_default()
}

fn toast_titles(h: &Harness<'static, Direct>) -> Vec<String> {
    h.state()
        .requests
        .take_toasts()
        .into_iter()
        .map(|t| t.title)
        .collect()
}

/// CHAT-112, CHAT-113, CHAT-116, CHAT-121, CHAT-122, APPA-409, APPA-410, APPA-411, APPA-421,
/// APPA-422, APPA-423.
#[test]
fn staging_update_and_remove() {
    let mut h = direct(RouteEngine::new(None), 0.25);
    type_enter(&mut h, "first");
    queue(&mut h, "second");
    queue(&mut h, "third");
    assert_eq!(staged(&h), ["second", "third"]);
    assert_eq!(field(&h), "");
    assert_eq!(h.get_all_by_label("next turn").count(), 2);
    assert!(h.query_by_label("second").is_some(), "pill text shown");

    queue(&mut h, "third");
    assert_eq!(staged(&h), ["second", "third"], "duplicate refused");
    let toasts = h.state().requests.take_toasts();
    assert_eq!(toasts[0].title, "Not staged");
    assert_eq!(toasts[0].desc, "already staged (same as the last item).");
    h.get_by_label("Cancel: put the text back in the composer")
        .click();
    h.run();
    assert_eq!(field(&h), "third");
    // Clear the refused text so Update has no draft to protect.
    for _ in 0..5 {
        h.key_press(Key::Backspace);
    }
    h.run();
    assert_eq!(field(&h), "");

    h.get_all_by_label("Update").next().expect("Update").click();
    h.run();
    assert_eq!(field(&h), "second");
    assert_eq!(staged(&h), ["third"]);
    assert_eq!(toast_titles(&h), ["Staged prompt back in the composer"]);

    // Update with a draft is refused and nothing moves.
    h.get_by_label("Update").click();
    h.run();
    assert_eq!(toast_titles(&h), ["Composer has a draft"]);
    assert_eq!(staged(&h), ["third"]);

    // Re-staged, it keeps its slot ahead of "third".
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    choose_queue(&mut h);
    assert_eq!(staged(&h), ["second", "third"]);

    h.get_all_by_label("Remove staged prompt")
        .nth(1)
        .expect("x")
        .click();
    h.run();
    assert_eq!(staged(&h), ["second"]);
}

/// CHAT-114: the first "next turn" item runs when the turn ends.
#[test]
fn turn_end_sends_the_first_staged_prompt() {
    let engine = RouteEngine::new(None);
    let mut h = direct(engine.clone(), 0.25);
    type_enter(&mut h, "first");
    queue(&mut h, "next");
    let chat = engine.take_held().pop().expect("chat reply");
    chat(Ok("{\"type\":\"done\",\"text\":\"ok\"}\n".to_owned()));
    h.run();
    assert_eq!(engine.paths(), ["/api/chat", "/api/chat"]);
    assert_eq!(engine.body(1)["text"], "next");
    assert_eq!(staged(&h), Vec::<String>::new());
}

/// omp stays while prompts wait (docs/parity/lean-start.md). The window starts it, not this area.
#[test]
fn omp_stays_while_prompts_are_staged() {
    let engine = RouteEngine::new(None);
    let mut h = direct(engine.clone(), 0.25);
    let needed = || *engine.needed.lock().expect("needed");
    type_enter(&mut h, "first");
    h.run_steps(20);
    assert_eq!(needed(), 0, "nothing is staged");
    queue(&mut h, "next");
    h.run_steps(20);
    assert_eq!(needed(), 1);
    h.run_steps(300);
    assert_eq!(needed(), 2, "again after a minute");
}

/// CHAT-115, CHAT-119, CHAT-127, APPA-406, APPA-415, APPA-416.
#[test]
fn stop_guard_stop_holds_and_send_now() {
    let engine = RouteEngine::new(None);
    let mut h = direct(engine.clone(), 0.01);
    type_enter(&mut h, "first");
    queue(&mut h, "later");
    // A press within 600 ms of Stop appearing counts as Send: nothing is cancelled.
    h.get_by_label("Stop").click();
    h.run();
    assert_eq!(
        engine.paths(),
        ["/api/chat"],
        "guarded press stopped nothing"
    );
    h.run_steps(70);
    h.get_by_label("Stop").click();
    h.run();
    assert_eq!(engine.paths(), ["/api/chat", "/api/chat/cancel"]);
    let mut held = engine.take_held();
    let cancel = held.pop().expect("cancel");
    cancel(Ok("{}".to_owned()));
    // The turn HUD repaints while its finish settles.
    h.run_steps(30);
    assert!(h.query_by_label("Send").is_some(), "turn ended");
    assert_eq!(staged(&h), ["later"], "Stop holds the queue");
    assert_eq!(engine.paths().len(), 2, "nothing auto-sent");

    // Send now never clobbers a draft.
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    h.get_by_role(Role::MultilineTextInput).type_text("d");
    h.run();
    h.get_by_label("Send now").click();
    h.run();
    assert_eq!(staged(&h), ["later"]);
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    h.key_press(Key::Backspace);
    h.run();
    h.get_by_label("Send now").click();
    h.run();
    assert_eq!(engine.paths().len(), 3);
    assert_eq!(engine.body(2)["text"], "later");
    assert_eq!(staged(&h), Vec::<String>::new());
}

/// CHAT-123, CHAT-124, CHAT-125, APPA-424, APPA-425, APPA-426, APPA-427, APPA-429, APPA-430.
#[test]
fn context_menu_copy_and_steer() {
    let engine = RouteEngine::new(None)
        .route("/api/interject", "{\"ok\":true,\"data\":{\"pending\":1}}")
        .route(
            "/api/interject",
            "{\"ok\":false,\"code\":\"cap\",\"error\":\"too many notes are waiting\"}",
        );
    let mut h = direct(engine.clone(), 0.25);
    type_enter(&mut h, "first");
    queue(&mut h, "note one");

    h.get_by_label("note one").click_secondary();
    h.run();
    h.get_by_label("Copy prompt").click();
    h.run();
    assert_eq!(toast_titles(&h), ["Copied"]);
    assert_eq!(staged(&h), ["note one"]);

    h.get_by_label("note one").click_secondary();
    h.run();
    h.get_by_label("Steer running turn").click();
    h.run();
    let paths = engine.paths();
    assert_eq!(paths.last().map(String::as_str), Some("/api/interject"));
    let body = engine.body(paths.len() - 1);
    assert_eq!(body["target"], "master");
    assert_eq!(body["text"], "note one");
    assert_eq!(body["live"], true);
    assert!(h.query_by_label("Pushed mid-turn: note one").is_some());
    assert_eq!(staged(&h), Vec::<String>::new());

    // A refused steer keeps the text staged and says the engine's reason.
    queue(&mut h, "note two");
    h.get_by_label("note two").click_secondary();
    h.run();
    h.get_by_label("Steer running turn").click();
    h.run();
    assert_eq!(staged(&h), ["note two"]);
    let toasts = h.state().requests.take_toasts();
    assert_eq!(toasts[0].title, "Push not delivered");
    assert!(
        toasts[0].desc.starts_with("Too many notes are waiting."),
        "{}",
        toasts[0].desc
    );

    h.get_by_label("note two").click_secondary();
    h.run();
    h.get_by_label("Copy and remove").click();
    h.run();
    assert_eq!(staged(&h), Vec::<String>::new());
    let toasts = h.state().requests.take_toasts();
    assert_eq!(toasts[0].title, "Copied and removed");
    assert_eq!(
        toasts[0].desc,
        "Paste it into the prompt bar to edit it, or keep it for later."
    );
}

#[test]
fn a_lost_connection_keeps_the_queue() {
    let engine = RouteEngine::new(None);
    let mut h = direct(engine.clone(), 0.25);
    type_enter(&mut h, "first");
    queue(&mut h, "next");
    let chat = engine.take_held().pop().expect("chat reply");
    chat(Err(EngineError::Failed("reset".to_owned())));
    h.run_steps(8);
    assert_eq!(engine.paths(), ["/api/chat"], "nothing auto-sent");
    assert_eq!(staged(&h), ["next"]);
}

#[test]
fn a_refused_steer_after_stop_keeps_the_text() {
    let engine = RouteEngine::new(None);
    let mut h = direct(engine.clone(), 0.01);
    type_enter(&mut h, "first");
    queue(&mut h, "note");
    // No route: the interject reply is held and refused only after Stop.
    h.get_by_label("note").click_secondary();
    h.run();
    h.get_by_label("Steer running turn").click();
    h.step();
    h.run_steps(70);
    h.get_by_label("Stop").click();
    h.run();
    let mut held = engine.take_held();
    held.pop().expect("cancel")(Ok("{}".to_owned()));
    h.run_steps(30);
    held.pop().expect("interject")(Err(EngineError::Failed("down".to_owned())));
    h.run_steps(30);
    assert_eq!(staged(&h), ["note"]);
}

/// A direct send drops the slot an Update remembered, so the next staged prompt goes last.
#[test]
fn direct_send_clears_the_update_slot() {
    let engine = RouteEngine::new(None);
    let mut h = direct(engine.clone(), 0.25);
    type_enter(&mut h, "first");
    queue(&mut h, "A");
    queue(&mut h, "B");
    h.get_all_by_label("Update").next().expect("Update").click();
    h.run();
    assert_eq!(field(&h), "A");
    let chat = engine.take_held().pop().expect("chat reply");
    chat(Ok("{\"type\":\"done\",\"text\":\"ok\"}\n".to_owned()));
    h.run();
    // The draft holds the queue; Enter sends A directly.
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(engine.body(1)["text"], "A");
    queue(&mut h, "C");
    assert_eq!(staged(&h), ["B", "C"]);
}

/// An edit chip shows the line counts of its code (app.ts toolChip(e.name, e.detail, e.code)).
#[test]
fn edit_chip_shows_line_counts() {
    const EDIT: &str = concat!(
        "{\"type\":\"token\",\"text\":\"I fixed the parser.\\n\\n\"}\n",
        "{\"type\":\"tool\",\"id\":\"c1\",\"name\":\"edit\",\"detail\":\"app.ts\",\"code\":{\"path\":\"app.ts\",\"oldText\":\"a\\n\",\"newText\":\"b\\nc\\n\"}}\n",
        "{\"type\":\"token\",\"text\":\"Done.\"}\n",
        "{\"type\":\"done\"}\n",
    );
    let mut h = direct(RouteEngine::new(Some(EDIT)), 0.25);
    type_enter(&mut h, "fix it");
    assert!(
        h.query_by_label("edit app.ts +2 -1").is_some(),
        "diffstat shown"
    );
}

/// CHAT-109, APPA-270, APPA-366: a chip between prose blocks replaces the step window.
#[test]
fn chips_between_prose_replace_the_window() {
    let mut h = direct(RouteEngine::new(Some(CHIPS)), 0.25);
    type_enter(&mut h, "test **it**");
    // APPA-209: the user prompt renders its inline markdown (no literal asterisks).
    assert!(h.query_by_label_contains("**it**").is_none());
    assert!(
        h.query_by_label("test it").is_some(),
        "read out as one text"
    );
    assert!(h.query_by_label("bash cargo test -p lucid-ui").is_some());
    assert!(h.query_by_label("I read the parser first.").is_some());
    assert!(h.query_by_label("The tests pass now.").is_some());
    assert!(
        h.query_by_label_contains("Running the chat tests")
            .is_none()
    );
}

/// CHAT-108, CHAT-141, CHAT-142, CHAT-179, CHAT-180, CHAT-181, CHAT-187, CHAT-188, CHAT-191,
/// CHAT-039, APPA-267, APPA-268, APPA-269, APPA-285, APPA-287, APPA-372.
#[test]
fn settled_turn_views() {
    let engine = RouteEngine::new(Some(TURN)).route("/api/subagents", RUNS);
    let mut h = direct(engine.clone(), 0.25);
    let dir = std::env::temp_dir().join(format!("lucid-chat-views-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    h.state_mut().area.set_downloads_dir(dir.clone());
    type_enter(&mut h, "fix the parser");

    // Sections open by default; the chevron folds one.
    assert!(
        h.query_by_label("The parser drops the last line.")
            .is_some()
    );
    h.get_by_label("Findings").click();
    h.run();
    assert!(
        h.query_by_label("The parser drops the last line.")
            .is_none()
    );
    assert!(h.query_by_label("Keep the tail after the loop.").is_some());
    // Every call fired before the prose, so no chips: the step window stays, folded to its summary.
    assert!(
        h.query_by_label_contains("Running the chat tests")
            .is_none()
    );
    open_steps(&mut h);
    assert!(
        h.query_by_label("Running the chat tests \u{b7} 1 m 5 s")
            .is_some()
    );

    // Failed calls: one badge, the list on click.
    assert!(h.query_by_label("$ cargo test").is_none());
    h.get_by_label("Tool Call Actions").click();
    h.run();
    assert!(h.query_by_label("$ cargo test").is_some());
    assert!(
        h.query_by_label("edit \u{b7} tool did not run: file is read-only")
            .is_some()
    );

    // Judgment window settles to its summary and opens to the report.
    h.get_by_label("Jev consulted \u{b7} 1 judgment").click();
    h.run();
    assert!(
        h.query_by_label(
            "Auto-thinking effort \u{b7} Jev (jev-latest) \u{b7} 412 ms \u{b7} 120 in \u{b7} 4 out"
        )
        .is_some()
    );
    assert!(
        h.query_by_label("level (choice) \u{b7} high \u{b7} 80%")
            .is_some()
    );

    // Delegation card: polled runs of this batch, a row opens to its assignment and steps.
    assert!(engine.paths().contains(&"/api/subagents".to_owned()));
    assert!(
        h.query_by_label("Delegated to task \u{b7} 2 subtasks")
            .is_some()
    );
    let row = "ParserFix \u{b7} edit \u{b7} src/parse.ts \u{b7} took 42 s \u{b7} 3 tools";
    h.get_by_label(row).click();
    h.run();
    assert!(h.query_by_label("edit src/parse.ts").is_some());
    h.get_by_label("ParserTest \u{b7} starting\u{2026} \u{b7} took 30 s \u{b7} 1 tool")
        .click();
    h.run();
    assert!(h.query_by_label("no activity yet").is_some());
    let polls = engine
        .paths()
        .iter()
        .filter(|p| *p == "/api/subagents")
        .count();
    h.run();
    assert_eq!(
        engine
            .paths()
            .iter()
            .filter(|p| *p == "/api/subagents")
            .count(),
        polls,
        "a settled card stops polling"
    );

    // Tool image: Download saves into the Downloads folder and names the path.
    assert!(h.query_by_label("Image from a tool").is_some());
    h.get_by_label("Download").click();
    h.run();
    let toasts = h.state().requests.take_toasts();
    assert_eq!(toasts[0].title, "Image saved");
    let saved = dir.join("lucid-image-1.png");
    assert_eq!(toasts[0].desc, saved.display().to_string());
    let bytes = std::fs::read(&saved).expect("saved");
    assert_eq!(&bytes[1..4], b"PNG");
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

/// CHAT-109, APPA-271: a chip opens to what the call did, its tool and time, and its arguments.
#[test]
fn a_chip_opens_to_its_call() {
    let mut h = direct(RouteEngine::new(Some(CHIPS)), 0.25);
    type_enter(&mut h, "test it");
    let chip = "bash cargo test -p lucid-ui";
    h.get_by_role_and_label(Role::Button, chip).click();
    h.run();
    assert!(h.query_by_label("Running the chat tests").is_some());
    assert!(h.query_by_label_contains("Tool: bash").is_some());
    h.get_by_role_and_label(Role::Button, chip).click();
    h.run();
    assert!(h.query_by_label_contains("Tool: bash").is_none());
}

const REPORT: &str = "Generate engineering report";

/// APPA-274, APPA-275, APPA-352: the footer of a settled turn with tools counts its steps, sends what
/// was observed, and offers the saved report.
#[test]
fn a_run_report_is_written_and_opens() {
    let saved = r#"{"ok":true,"data":{"kind":"brief","id":"7","rel":"7-evals.md","title":"Run"}}"#;
    let engine = RouteEngine::new(Some(TURN))
        .route("/api/subagents", RUNS)
        .route("/api/eval/report", saved);
    let mut h = direct(engine.clone(), 0.25);
    type_enter(&mut h, "fix the parser");
    assert!(
        h.query_by_label("\u{b7} 3 steps \u{b7} 0 files").is_some(),
        "the run's figures"
    );
    h.get_by_label(REPORT).click();
    h.run();
    let at = engine
        .paths()
        .iter()
        .position(|p| p == "/api/eval/report")
        .expect("the report was asked for");
    let body = engine.body(at);
    assert_eq!(body["tools"].as_array().map(Vec::len), Some(3));
    assert_eq!(body["failures"].as_array().map(Vec::len), Some(2));
    assert_eq!(body["subagents"], 1);
    assert!(h.query_by_label("Run report ready:").is_some());
    h.get_by_label("Open in Reports").click();
    h.run();
    let opened = h.state().requests.take_events().into_iter().any(|e| {
        e.get::<lucid_ui::areas::reports::OpenReport>()
            .is_some_and(|o| o.rel == "7-evals.md")
    });
    assert!(opened, "the report opens in the Reports viewer");
}

/// APPA-352: an answer without a tool call has no footer.
#[test]
fn a_plain_answer_offers_no_report() {
    let plain = concat!(
        r#"{"type":"token","text":"Four."}"#,
        "\n",
        r#"{"type":"done"}"#,
        "\n"
    );
    let mut h = direct(RouteEngine::new(Some(plain)), 0.25);
    type_enter(&mut h, "what is 2 + 2?");
    assert!(h.query_by_label("Four.").is_some());
    assert!(h.query_by_label(REPORT).is_none());
}

/// A report that could not be saved says so, and the button is back for another try.
#[test]
fn a_failed_report_can_be_asked_for_again() {
    let engine = RouteEngine::new(Some(CHIPS)).route(
        "/api/eval/report",
        r#"{"ok":false,"error":"could not save report"}"#,
    );
    let mut h = direct(engine, 0.25);
    type_enter(&mut h, "test it");
    h.get_by_label(REPORT).click();
    h.run();
    let toasts = h.state().requests.take_toasts();
    assert_eq!(toasts[0].title, "Could not generate report");
    assert!(h.query_by_label(REPORT).is_some());
}

/// Opens the settled step window by its summary ("5 steps ...").
fn open_steps<S: 'static>(h: &mut Harness<'static, S>) {
    h.get_by(|n| {
        n.role() == Role::DisclosureTriangle && n.label().is_some_and(|l| l.contains(" step"))
    })
    .click();
    h.run();
}

/// CHAT-135, CHAT-136, CHAT-137, CHAT-138.
#[test]
fn step_window_folds_short_calls() {
    let mut h = direct(RouteEngine::new(Some(STEPS)), 0.25);
    type_enter(&mut h, "check");
    open_steps(&mut h);
    // Neighbours fold together; a long call has its own row, and what follows it folds anew.
    h.get_by_label("Read 2 files").click();
    h.run();
    h.get_by_label("Processing (1)").click();
    h.run();
    assert_eq!(h.get_all_by_label("Reading src/a.ts").count(), 2);
    let row = "Running the chat tests \u{b7} 1 m 5 s";
    assert!(h.query_by_label("cargo test -p lucid-ui").is_none());
    h.get_by_label(row).click();
    h.run();
    assert!(h.query_by_label("cargo test -p lucid-ui").is_some());
}

/// CHAT-149, APPA-385: the slow notice names the open calls; one toast per turn.
#[test]
fn slow_notice_and_one_toast() {
    let mut h = direct(RouteEngine::new(Some(SLOW)), 0.25);
    type_enter(&mut h, "build");
    let toasts = h.state().requests.take_toasts();
    assert_eq!(toasts.len(), 1, "{toasts:?}");
    assert_eq!(
        toasts[0].desc.lines().nth(1),
        Some("Waiting on: bash cargo build (12m) \u{b7} task ParserFix (3m)")
    );
    // The status line names the wait; the thread itself stays quiet, as in the original.
    assert!(
        h.query_by_label_contains("waiting on 2 tasks").is_some(),
        "phase line"
    );
}

fn shell(engine: RouteEngine, theme: &str, size: Vec2) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(engine));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .with_max_steps(8)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    h
}

fn save(h: &mut Harness<'static, Shell>, name: &str) {
    let report = audit_harness(h);
    assert!(report.is_clean(), "{name}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
}

/// The staged stack while a turn runs.
fn stack_evidence(theme: &str, size: Vec2, tag: &str) {
    let mut h = shell(RouteEngine::new(None), theme, size);
    type_enter(&mut h, "Refactor the parser");
    queue(
        &mut h,
        "Then add a regression test for the dropped last line and run the whole chat suite",
    );
    queue(&mut h, "Summarize what changed");
    save(&mut h, &format!("CHAT-112-after-{tag}"));
    type_enter(&mut h, "Also check the Windows paths");
    save(&mut h, &format!("APPA-486-after-{tag}"));
}

/// A settled tool-using turn with its badge and judgment window open.
fn turn_evidence(theme: &str, size: Vec2, tag: &str) {
    let engine = RouteEngine::new(Some(TURN)).route("/api/subagents", RUNS);
    let mut h = shell(engine, theme, size);
    type_enter(&mut h, "Fix the parser");
    h.get_by_label("Tool Call Actions").click();
    h.run();
    // The tool's picture is decoded on another thread; the still is taken once it is drawn.
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while h.query_by_label("image from a tool").is_none() {
        assert!(
            std::time::Instant::now() < end,
            "{tag}: the picture never came"
        );
        h.step();
    }
    h.run();
    save(&mut h, &format!("CHAT-108-after-{tag}"));
}

#[test]
fn stack_lucid_dark_wide() {
    stack_evidence("lucid-dark", WIDE, "lucid-dark-wide");
}

#[test]
fn stack_lucid_dark_narrow() {
    stack_evidence("lucid-dark", NARROW, "lucid-dark-narrow");
}

#[test]
fn stack_lucid_light_wide() {
    stack_evidence("lucid-light", WIDE, "lucid-light-wide");
}

#[test]
fn stack_lucid_light_narrow() {
    stack_evidence("lucid-light", NARROW, "lucid-light-narrow");
}

#[test]
fn turn_lucid_dark_wide() {
    turn_evidence("lucid-dark", WIDE, "lucid-dark-wide");
}

#[test]
fn turn_lucid_dark_narrow() {
    turn_evidence("lucid-dark", NARROW, "lucid-dark-narrow");
}

#[test]
fn turn_lucid_light_wide() {
    turn_evidence("lucid-light", WIDE, "lucid-light-wide");
}

#[test]
fn turn_lucid_light_narrow() {
    turn_evidence("lucid-light", NARROW, "lucid-light-narrow");
}

/// APPA-486, APPA-489, APPA-491: a send mid-turn asks first; Cancel and Push mid-turn.
#[test]
fn chooser_cancels_or_pushes() {
    let engine =
        RouteEngine::new(None).route("/api/interject", "{\"ok\":true,\"data\":{\"pending\":1}}");
    let mut h = direct(engine.clone(), 0.25);
    type_enter(&mut h, "first");
    type_enter(&mut h, "also this");
    assert_eq!(staged(&h), Vec::<String>::new(), "nothing staged unasked");
    assert_eq!(field(&h), "");
    h.get_by_label("Cancel: put the text back in the composer")
        .click();
    h.run();
    assert_eq!(field(&h), "also this");
    assert!(h.query_by_label("Queue for next turn").is_none());

    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.get_by_label("Push mid-turn").click();
    h.run();
    assert_eq!(engine.paths(), ["/api/chat", "/api/interject"]);
    assert_eq!(engine.body(1)["text"], "also this");
    assert!(h.query_by_label("Pushed mid-turn: also this").is_some());
}
