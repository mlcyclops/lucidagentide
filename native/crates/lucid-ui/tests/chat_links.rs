// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A link in an answer, in the whole window with real presses: what the engine says about a file decides what
//! opens, a file outside the workspace asks first, and sound and video play in a dialog.
//!
//! `LUCID_SHOTS=<folder>` keeps a picture of each state.

mod chat_fake;
mod lockdown_off;

use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chat_fake::stream_over;
use egui::accesskit::Role;
use egui::{Key, PointerButton, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_api::knowledge::encode_uri_component;
use lucid_ui::areas::chat::ChatArea;
use lucid_ui::areas::preview::{Desktop, PathCall};
use lucid_ui::areas::{
    Area, AreaCtx, AreaId, Engine, EngineCall, EngineError, EngineReply, EngineStream, Requests,
    ShellEvent, StreamCall,
};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;
use lucid_webview::message::LucidMessage;
use lucid_webview::views::{Command, Event, Source, ViewId, Views};
use serde_json::{Value, json};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
const ASK: &str = "Play a file outside this workspace?";
/// A name long enough that the dialog's title has to be cut.
const LONG: &str = "a-very-long-recording-name-of-the-city-walk-from-the-harbour-to-the-old-town-hall-take-seven-final-cut.mp4";

const ANSWER: &str = "[notes](docs/notes.md)\n\n[source](src/app.ts)\n\n[film](cut.mp4)\n\n\
    [sound](theme.mp3)\n\n[export](file:///exports/city.mp4)\n\n[gone](gone.md)\n\n\
    [share](//host/share/x.md)\n\n[script](javascript:alert(1))\n\n[top](#top)\n\n[broken](broken.md)\n\n\
    [paper](file:///papers/city%20plan.pdf)\n\n[office](plan.docx)";

const ASK_DOCUMENT: &str = "Open a document outside this workspace?";
/// The paper outside the workspace, as the engine names it.
const PAPER: &str = "/papers/a/folder/whose/name/is/long/enough/that/the/path/takes/two/lines/in/the/dialog/city plan.pdf";

/// The engine: the answer with its links, and for each file link what `file` says.
#[derive(Clone)]
struct Fake {
    /// Path and body of every call these tests are about.
    calls: Arc<Mutex<Vec<(String, String)>>>,
    /// The replies to `/api/chat/file-link`, when the test answers them itself.
    held: Option<Arc<Mutex<Vec<EngineReply>>>>,
    /// Where `theme.mp3`, `cut.mp4` and the file outside are.
    folder: String,
    /// The answer whose links the tests press.
    answer: &'static str,
}

impl fmt::Debug for Fake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Fake")
    }
}

impl Fake {
    fn new(folder: &str) -> Self {
        Self {
            calls: Arc::default(),
            held: None,
            folder: folder.to_owned(),
            answer: ANSWER,
        }
    }

    /// The engine's answer to a link, and to the document at `confirmed` the user allowed.
    fn file(&self, href: &str, confirmed: Option<&str>) -> Value {
        let at = |name: &str| format!("{}/{name}", self.folder);
        let document = |path: &str, outside: bool| json!({ "path": path, "document": true, "outside": outside, "confirmed": confirmed == Some(path) });
        match href {
            "file%3A///papers/city%20plan.pdf" => document(PAPER, true),
            // Another file by now than the one the user read the path of.
            "plan.docx" if confirmed.is_some() => document(&at("other.docx"), false),
            "plan.docx" => document(&at("plan.docx"), false),
            "docs/notes.md" => json!({ "path": at("docs/notes.md"), "preview": true }),
            "src/app.ts" => json!({ "path": at("src/app.ts"), "preview": false }),
            "cut.mp4" => json!({ "path": at("cut.mp4"), "media": "video/mp4", "outside": false }),
            "theme.mp3" => {
                json!({ "path": at("theme.mp3"), "media": "audio/mpeg", "outside": false })
            }
            "file%3A///exports/city.mp4" => {
                json!({ "path": at(LONG), "media": "video/mp4", "outside": true })
            }
            "gone.md" => json!({ "error": "File not found or unreadable in this workspace." }),
            _ => json!({ "error": "Choose a file inside this chat's workspace." }),
        }
    }

    /// The calls to `path`, their bodies.
    fn bodies(&self, path: &str) -> Vec<String> {
        let calls = self.calls.lock().expect("calls");
        calls
            .iter()
            .filter(|(p, _)| p.split('?').next() == Some(path))
            .map(|(p, body)| {
                if body.is_empty() {
                    p.clone()
                } else {
                    body.clone()
                }
            })
            .collect()
    }

    /// Whether anything was opened: a preview or an editor read.
    fn opened(&self) -> bool {
        !self.bodies("/api/preview/file").is_empty() || !self.bodies("/api/editor/file").is_empty()
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        let body = call.body.unwrap_or_default();
        let route = call.path.split('?').next().unwrap_or_default();
        if !matches!(
            route,
            "/api/chat" | "/api/chat/file-link" | "/api/preview/file" | "/api/editor/file"
        ) {
            return;
        }
        self.calls
            .lock()
            .expect("calls")
            .push((call.path.clone(), body.clone()));
        match route {
            "/api/chat" => reply(Ok(format!(
                "{}\n",
                json!({ "type": "done", "text": self.answer })
            ))),
            "/api/chat/file-link" => {
                if let Some(held) = &self.held {
                    held.lock().expect("held").push(reply);
                    return;
                }
                let asked: Value = serde_json::from_str(&body).expect("JSON body");
                let href = asked["href"].as_str().expect("href");
                if href == "broken.md" {
                    return reply(Err(EngineError::Failed("timed out".to_owned())));
                }
                let data = self.file(href, asked["confirmedPath"].as_str());
                reply(Ok(json!({ "ok": true, "data": data }).to_string()));
            }
            "/api/editor/file" => reply(Ok(json!({ "ok": true, "data": {
                "ok": true,
                "content": "const answer = 42;",
                "path": format!("{}/src/app.ts", self.folder),
                "sha256": "abc",
            } })
            .to_string())),
            _ => reply(Ok(json!({ "ok": true, "data": null }).to_string())),
        }
    }

    fn is_running(&self) -> bool {
        true
    }

    fn src_url(&self, path_and_query: &str) -> Option<String> {
        Some(format!("http://127.0.0.1:1{path_and_query}&t=tok"))
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        stream_over(self, call)
    }
}

/// What the window asked of the system, and its web views.
struct Window {
    h: Harness<'static, Shell>,
    views: Views,
    /// Paths handed to the system's program.
    system: Arc<Mutex<Vec<String>>>,
}

/// What the window can play itself.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Player {
    WebView,
    System,
}

/// The web views, and the desktop that records what the system is handed, installed for the window behind `ctx`.
fn desktop(ctx: &egui::Context, player: Player) -> (Views, Arc<Mutex<Vec<String>>>) {
    let views = Views::default();
    let system = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&system);
    let open: PathCall = Arc::new(move |path| {
        log.lock().expect("log").push(path.to_owned());
        true
    });
    Desktop {
        views: (player == Player::WebView).then(|| views.clone()),
        show_in_folder: Arc::new(|_| false),
        open_file: open,
    }
    .install(ctx);
    (views, system)
}

/// Types a prompt, which the fake engine answers with its links.
fn ask<S>(h: &mut Harness<'static, S>) {
    h.run();
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    h.get_by_role(Role::MultilineTextInput).type_text("links");
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

/// The window with the answer and its links on screen.
fn window(engine: &Fake, theme: &str, size: Vec2, player: Player) -> Window {
    let mut shell = Shell::new(Box::new(engine.clone()));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .with_max_steps(64)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    let (views, system) = desktop(&h.ctx, player);
    ask(&mut h);
    Window { h, views, system }
}

impl Window {
    /// A press with the pointer, then frames until the answers have landed.
    fn press(&mut self, label: &str) {
        self.h.get_by_label(label).click();
        self.settle();
    }

    /// A fixed number of frames: a toast's countdown keeps the window painting.
    fn settle(&mut self) {
        self.h.run_steps(12);
    }

    /// Frames until `done`, for what a thread of its own answers.
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        for _ in 0..500 {
            self.h.run_steps(2);
            if done(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("never {what}");
    }

    /// The view the player opened.
    fn page(&self) -> ViewId {
        self.views
            .take_commands()
            .into_iter()
            .find_map(|c| match c {
                Command::Load(id, _) => Some(id),
                _ => None,
            })
            .expect("a page")
    }

    /// The page, or the frame around it, sends `kind`.
    fn sends(&mut self, view: ViewId, kind: &str) {
        let message = LucidMessage {
            kind: kind.to_owned(),
            fields: serde_json::Map::new(),
        };
        self.views.push(view, Event::Message(message));
        self.settle();
    }

    fn says(&self, text: &str) -> bool {
        self.h.query_all_by_label_contains(text).next().is_some()
    }

    fn dialog(&self, name: &str) -> bool {
        self.h.query_by_role_and_label(Role::Dialog, name).is_some()
    }

    /// The addresses the web view was told to play, and how many pages were closed since the last look.
    fn pages(&self) -> (Vec<String>, usize) {
        let mut loaded = Vec::new();
        let mut closed = 0;
        for command in self.views.take_commands() {
            match command {
                Command::Load(
                    _,
                    Source::Document {
                        mime,
                        body,
                        sandbox,
                    },
                ) => {
                    assert_eq!(mime, lucid_webview::policy::MEDIA_PAGE, "the media page");
                    assert_eq!(sandbox, Some("allow-scripts"), "no origin of the engine's");
                    let page = String::from_utf8(body).expect("utf-8");
                    let src = page
                        .split("src=\"")
                        .nth(1)
                        .and_then(|s| s.split('"').next());
                    loaded.push(
                        src.expect("an element with an address")
                            .replace("&amp;", "&"),
                    );
                }
                Command::Close(_) => closed += 1,
                _ => {}
            }
        }
        (loaded, closed)
    }

    fn shot(&mut self, name: &str) {
        if let Ok(folder) = std::env::var("LUCID_SHOTS") {
            self.h
                .render()
                .expect("render")
                .save(format!("{folder}/{name}.png"))
                .expect("save");
        }
    }

    /// Clean, but for what a toast floats over: every toast of the window lies over the chrome below it.
    fn audit(&self, name: &str) {
        let mut report = audit_harness(&self.h);
        report
            .violations
            .retain(|v| !v.message.contains("Dismiss notification"));
        assert!(report.is_clean(), "{name}: {report:?}");
    }
}

#[test]
fn a_workspace_document_opens_in_preview_and_source_in_the_editor() {
    let engine = Fake::new("/work");
    let mut w = window(&engine, "lucid-dark", WIDE, Player::WebView);
    w.press("source");
    assert_eq!(
        engine.bodies("/api/chat/file-link"),
        [r#"{"href":"src/app.ts"}"#]
    );
    assert_eq!(
        engine.bodies("/api/editor/file"),
        [r#"{"path":"/work/src/app.ts"}"#]
    );
    assert!(w.says("app.ts"), "the editor names the file");
    assert_eq!(engine.bodies("/api/preview/file"), Vec::<String>::new());

    let engine = Fake::new("/work");
    let mut w = window(&engine, "lucid-dark", WIDE, Player::WebView);
    assert_ne!(w.h.state().nav().main(), AreaId::Preview);
    w.press("notes");
    assert_eq!(
        w.h.state().nav().main(),
        AreaId::Preview,
        "Preview is in front"
    );
    assert_eq!(
        engine.bodies("/api/preview/file"),
        ["/api/preview/file?path=%2Fwork%2Fdocs%2Fnotes.md"]
    );
    assert_eq!(engine.bodies("/api/editor/file"), Vec::<String>::new());
}

#[test]
fn the_middle_button_opens_a_file_link_too() {
    let engine = Fake::new("/work");
    let mut w = window(&engine, "lucid-dark", WIDE, Player::WebView);
    let at = w.h.get_by_label("source").rect().center();
    w.h.drag_at(at);
    w.h.drop_at(at);
    w.h.event(egui::Event::PointerButton {
        pos: at,
        button: PointerButton::Middle,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    w.h.event(egui::Event::PointerButton {
        pos: at,
        button: PointerButton::Middle,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    w.settle();
    assert_eq!(
        engine.bodies("/api/chat/file-link").len(),
        2,
        "both buttons"
    );
}

#[test]
fn a_refused_link_says_the_engines_reason_and_opens_nothing() {
    let engine = Fake::new("/work");
    let mut w = window(&engine, "lucid-dark", WIDE, Player::WebView);
    w.press("gone");
    assert!(w.says("Couldn't open the file"));
    assert!(w.says("File not found or unreadable in this workspace."));
    // A share is no scheme: the engine is asked, and it refuses.
    w.press("share");
    assert!(w.says("Choose a file inside this chat's workspace."));
    assert_eq!(engine.bodies("/api/chat/file-link").len(), 2);
    assert!(!engine.opened(), "nothing opened");
    assert_eq!(w.pages(), (Vec::new(), 0));

    // A scheme the chat drops is plain text, and the page's own anchor is nothing to ask about.
    w.press("script");
    w.press("top");
    assert_eq!(engine.bodies("/api/chat/file-link").len(), 2);
    assert!(!w.says("Link not opened"));

    w.press("broken");
    assert!(w.says("The workspace is unavailable."));
}

#[test]
fn a_file_outside_the_workspace_asks_and_cancel_plays_nothing() {
    let folder = media_folder("outside");
    let engine = Fake::new(&folder);
    let mut w = window(&engine, "lucid-dark", WIDE, Player::WebView);
    w.press("export");
    assert_eq!(
        engine.bodies("/api/chat/file-link"),
        [r#"{"href":"file%3A///exports/city.mp4"}"#]
    );
    assert!(w.says(ASK));
    assert!(w.says(LONG), "the exact file is named");
    assert!(!w.dialog(LONG), "nothing plays before the answer");

    w.press("Cancel");
    assert!(!w.says(ASK));
    assert!(!w.dialog(LONG));
    assert_eq!(w.pages(), (Vec::new(), 0));

    w.press("export");
    w.press("Play once");
    assert!(w.dialog(LONG));
    let (loaded, _) = w.pages();
    let path = encode_uri_component(&format!("{folder}/{LONG}"));
    assert_eq!(
        loaded,
        [format!(
            "http://127.0.0.1:1/api/chat/media?href=file%253A%2F%2F%2Fexports%2Fcity.mp4\
             &path={path}&outside=yes&t=tok"
        )]
    );
    assert!(!w.says("Couldn't play the file"), "the file is there");
    w.h.key_press(Key::Escape);
    w.settle();
    assert!(!w.dialog(LONG));
    assert_eq!(w.pages(), (Vec::new(), 1), "the sound stops with the page");
    std::fs::remove_dir_all(&folder).expect("cleanup");
}

#[test]
fn a_file_outside_that_is_gone_closes_the_player_and_says_so() {
    let folder = media_folder("gone");
    std::fs::remove_file(format!("{folder}/{LONG}")).expect("remove");
    let engine = Fake::new(&folder);
    let mut w = window(&engine, "lucid-dark", WIDE, Player::WebView);
    w.press("export");
    w.h.get_by_label("Play once").click();
    w.until("said", |w| w.says("Couldn't play the file"));
    assert!(!w.dialog(LONG));
    let (loaded, closed) = w.pages();
    assert_eq!(
        (loaded.len(), closed),
        (1, 1),
        "the page goes with the dialog"
    );
    w.shot("gone-outside");
    std::fs::remove_dir_all(&folder).expect("cleanup");
}

#[test]
fn escape_in_the_page_closes_the_player_and_returns_the_keyboard() {
    let engine = Fake::new("/work");
    let mut w = window(&engine, "lucid-dark", WIDE, Player::WebView);
    w.h.get_by_label("sound").focus();
    w.settle();
    w.h.key_press(Key::Enter);
    w.settle();
    let view = w.page();
    w.sends(view, "preview-size");
    assert!(w.dialog("theme.mp3"), "no other message closes it");
    w.views.take_commands();
    w.sends(view, "host-escape");
    assert!(!w.dialog("theme.mp3"));
    let commands = w.views.take_commands();
    let at = |wanted: &Command| commands.iter().position(|c| c == wanted);
    let (blur, close) = (at(&Command::Blur(view)), at(&Command::Close(view)));
    assert!(
        blur.is_some() && blur < close,
        "the window gets the keyboard from the page: {commands:?}"
    );
    assert!(w.h.get_by_label("sound").accesskit_node().is_focused());
}

#[test]
fn a_document_for_another_app_opens_only_after_the_answer_and_asks_each_time() {
    let engine = Fake::new("/work");
    let mut w = window(&engine, "lucid-dark", WIDE, Player::WebView);
    let sent = || engine.bodies("/api/chat/file-link");
    for no in ["Cancel", "Escape"] {
        w.press("paper");
        assert!(w.dialog(ASK_DOCUMENT));
        assert!(w.says(PAPER), "the whole path is there to read");
        match no {
            "Escape" => w.h.key_press(Key::Escape),
            button => w.h.get_by_label(button).click(),
        }
        w.settle();
        assert!(!w.dialog(ASK_DOCUMENT), "{no}");
    }
    let plain = r#"{"href":"file%3A///papers/city%20plan.pdf"}"#;
    assert_eq!(sent(), [plain, plain], "a no asks nothing more");

    w.press("paper");
    w.press("Open once");
    assert!(!w.dialog(ASK_DOCUMENT));
    let asked: Value = serde_json::from_str(&sent()[3]).expect("JSON");
    assert_eq!(asked["confirmedPath"], PAPER, "the engine looks once more");
    w.until("opened", |w| !w.system.lock().expect("log").is_empty());
    assert_eq!(*w.system.lock().expect("log"), [PAPER]);
    assert!(!w.says("Couldn't open the file"));

    w.press("paper");
    assert!(w.dialog(ASK_DOCUMENT), "a yes counts once");
}

#[test]
fn the_keyboard_answers_a_question_about_a_document_and_returns_to_the_link() {
    let engine = Fake::new("/work");
    let mut w = window(&engine, "lucid-dark", WIDE, Player::WebView);
    w.h.get_by_label("paper").focus();
    w.settle();
    w.h.key_press(Key::Enter);
    w.settle();
    assert!(w.dialog(ASK_DOCUMENT));
    w.h.key_press(Key::Tab);
    w.settle();
    assert!(w.h.get_by_label("Cancel").accesskit_node().is_focused());
    w.h.key_press(Key::Escape);
    w.settle();
    assert!(!w.dialog(ASK_DOCUMENT));
    assert!(w.h.get_by_label("paper").accesskit_node().is_focused());
}

#[test]
fn a_document_that_changed_before_the_answer_does_not_open() {
    let engine = Fake::new("/work");
    let mut w = window(&engine, "lucid-dark", WIDE, Player::WebView);
    w.press("office");
    assert!(w.dialog("Open in the default app?"));
    assert!(w.says("/work/plan.docx"));
    w.press("Open once");
    assert!(w.says("The file or chat has changed."));
    assert!(w.system.lock().expect("log").is_empty());
    assert!(!engine.opened(), "nor the editor");
}

#[test]
fn a_question_about_a_document_takes_no_press_meant_for_the_thread() {
    let engine = Fake::new("/work");
    let (mut h, _views) = Direct::open(&engine);
    h.get_by_label("paper").click();
    h.run_steps(3);
    h.get_by_label("Open once").click();
    h.run_steps(3);
    assert!(
        h.query_by_label("Open once").is_some(),
        "too early to count"
    );
    Direct::raise(&mut h, &ShellEvent::SessionOpened { id: "s2".into() });
    assert!(h.query_by_label("Open once").is_none(), "another session");
    assert_eq!(engine.bodies("/api/chat/file-link").len(), 1);
}

#[test]
fn an_outside_question_ends_with_the_next_file_link() {
    let engine = Fake::new("/work");
    let mut w = window(&engine, "lucid-dark", WIDE, Player::WebView);
    w.press("export");
    assert!(w.says(ASK));
    w.press("gone");
    assert!(!w.says(ASK), "the older question goes");
}

#[test]
fn a_video_of_the_workspace_plays_at_once_and_close_stops_it() {
    let engine = Fake::new("/work");
    let mut w = window(&engine, "lucid-dark", WIDE, Player::WebView);
    w.press("film");
    assert!(!w.says(ASK));
    assert!(w.dialog("cut.mp4"));
    assert!(
        w.h.query_by_role_and_label(Role::Video, "cut.mp4")
            .is_some()
    );
    let (loaded, _) = w.pages();
    assert_eq!(
        loaded,
        ["http://127.0.0.1:1/api/chat/media?href=cut.mp4&path=%2Fwork%2Fcut.mp4&t=tok"]
    );
    assert!(
        w.h.get_by_label("Close").accesskit_node().is_focused(),
        "the dialog takes the keyboard"
    );
    w.press("Close");
    assert!(!w.dialog("cut.mp4"));
    assert_eq!(w.pages(), (Vec::new(), 1));
}

#[test]
fn the_keyboard_opens_the_player_and_gets_its_link_back() {
    let engine = Fake::new("/work");
    let mut w = window(&engine, "lucid-dark", WIDE, Player::WebView);
    w.h.get_by_label("sound").focus();
    w.settle();
    w.h.key_press(Key::Enter);
    w.settle();
    assert!(
        w.h.query_by_role_and_label(Role::Audio, "theme.mp3")
            .is_some()
    );
    w.h.key_press(Key::Escape);
    w.settle();
    assert!(!w.dialog("theme.mp3"));
    assert!(w.h.get_by_label("sound").accesskit_node().is_focused());
}

#[test]
fn a_late_answer_does_not_replace_the_newer_link() {
    let mut engine = Fake::new("/work");
    let held: Arc<Mutex<Vec<EngineReply>>> = Arc::default();
    engine.held = Some(Arc::clone(&held));
    let mut w = window(&engine, "lucid-dark", WIDE, Player::WebView);
    w.press("notes");
    w.press("film");
    let mut replies = std::mem::take(&mut *held.lock().expect("held")).into_iter();
    let (first, second) = (
        replies.next().expect("first"),
        replies.next().expect("second"),
    );
    let answer = |href| Ok(json!({ "ok": true, "data": engine.file(href, None) }).to_string());
    second(answer("cut.mp4"));
    first(answer("docs/notes.md"));
    w.settle();
    assert!(w.dialog("cut.mp4"));
    assert!(!engine.opened(), "the older link opens nothing");
}

#[test]
fn a_web_view_that_does_not_start_offers_the_system_player() {
    let engine = Fake::new("/work");
    let mut w = window(&engine, "lucid-dark", WIDE, Player::WebView);
    w.press("film");
    let view = w
        .views
        .take_commands()
        .into_iter()
        .find_map(|c| match c {
            Command::Load(id, _) => Some(id),
            _ => None,
        })
        .expect("a page");
    w.views.push(
        view,
        lucid_webview::views::Event::Failed("no web view".to_owned()),
    );
    w.settle();
    assert!(w.dialog("cut.mp4"), "the dialog stays");
    assert!(w.h.query_by_label("Open in system player").is_some());
    assert_eq!(
        w.system.lock().expect("log").len(),
        0,
        "nothing opens without a press"
    );
}

/// A folder with a real `cut.mp4`, `theme.mp3` and [`LONG`], as its own path names it.
fn media_folder(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("lucid-links-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("folder");
    for file in ["cut.mp4", "theme.mp3", LONG] {
        std::fs::write(dir.join(file), b"x").expect("file");
    }
    let real = std::fs::canonicalize(&dir).expect("real folder");
    real.to_str()
        .expect("utf-8")
        .trim_start_matches(r"\\?\")
        .replace('\\', "/")
}

/// The test compares the path as the file system writes it, which on Windows has other separators.
#[cfg(unix)]
#[test]
fn the_system_player_is_offered_under_the_page_too() {
    let folder = media_folder("under");
    let engine = Fake::new(&folder);
    let mut w = window(&engine, "lucid-dark", WIDE, Player::WebView);
    w.press("film");
    assert!(
        w.h.query_by_role_and_label(Role::Video, "cut.mp4")
            .is_some()
    );
    assert!(!w.says("This window can't play it."));
    assert!(w.system.lock().expect("log").is_empty(), "not by itself");
    w.views.take_commands();
    w.h.get_by_label("Open in system player").click();
    w.until("closed", |w| !w.dialog("cut.mp4"));
    assert_eq!(
        *w.system.lock().expect("log"),
        [format!("{folder}/cut.mp4")]
    );
    assert_eq!(w.pages(), (Vec::new(), 1), "the page stops playing");
    std::fs::remove_dir_all(&folder).expect("cleanup");
}

#[cfg(unix)]
#[test]
fn without_web_views_the_file_goes_to_the_system_player() {
    let folder = media_folder("system");
    let engine = Fake::new(&folder);
    let mut w = window(&engine, "lucid-dark", WIDE, Player::System);
    w.press("film");
    assert!(w.dialog("cut.mp4"));
    assert!(
        w.system.lock().expect("log").is_empty(),
        "not before the press"
    );
    w.h.get_by_label("Open in system player").click();
    w.until("closed", |w| !w.dialog("cut.mp4"));
    assert_eq!(
        *w.system.lock().expect("log"),
        [format!("{folder}/cut.mp4")]
    );

    // What the path leads to is no longer the file that was shown.
    std::fs::remove_file(format!("{folder}/cut.mp4")).expect("remove");
    std::os::unix::fs::symlink("/bin/sh", format!("{folder}/cut.mp4")).expect("link");
    w.press("film");
    w.h.get_by_label("Open in system player").click();
    w.until("said", |w| w.says("Couldn't play the file"));
    assert!(w.dialog("cut.mp4"), "the dialog stays");
    assert_eq!(
        w.system.lock().expect("log").len(),
        1,
        "nothing more opened"
    );
    std::fs::remove_dir_all(&folder).expect("cleanup");
}

/// Every new control pressed and every new state drawn, in both themes, from the smallest window to the largest.
#[test]
fn link_states_fit_every_window() {
    let sizes = [
        (NARROW, "940x600"),
        (WIDE, "1320x860"),
        (Vec2::new(1920.0, 1080.0), "1920x1080"),
        (Vec2::new(2560.0, 1440.0), "2560x1440"),
    ];
    for (theme, (size, name)) in ["lucid-dark", "lucid-light"]
        .into_iter()
        .flat_map(|theme| sizes.map(|size| (theme, size)))
    {
        let tag = format!("{name}-{theme}");
        let folder = media_folder(&format!("fit-{tag}"));
        let engine = Fake::new(&folder);
        let mut w = window(&engine, theme, size, Player::WebView);
        w.shot(&format!("{tag}-0-answer"));
        w.press("gone");
        w.audit(&format!("{tag} refused"));
        w.shot(&format!("{tag}-1-refused"));
        w.press("export");
        w.audit(&format!("{tag} ask"));
        w.shot(&format!("{tag}-2-ask"));
        w.press("Cancel");
        assert!(!w.says(ASK), "{tag}");
        w.press("paper");
        w.audit(&format!("{tag} document"));
        w.shot(&format!("{tag}-7-document"));
        w.press("Cancel");
        assert!(!w.dialog(ASK_DOCUMENT), "{tag}");
        w.press("export");
        w.press("Play once");
        w.audit(&format!("{tag} video"));
        w.shot(&format!("{tag}-3-video"));
        w.press("Close");
        assert!(!w.dialog(LONG), "{tag}");
        w.press("sound");
        w.audit(&format!("{tag} sound"));
        w.shot(&format!("{tag}-4-sound"));
        w.h.key_press(Key::Escape);
        w.settle();
        assert!(!w.dialog("theme.mp3"), "{tag}");

        let mut w = window(&engine, theme, size, Player::System);
        w.press("export");
        w.press("Play once");
        w.audit(&format!("{tag} system"));
        w.shot(&format!("{tag}-5-system"));
        // The file goes while the dialog is open, so the system is handed nothing.
        std::fs::remove_file(format!("{folder}/{LONG}")).expect("remove");
        w.h.get_by_label("Open in system player").click();
        w.until("said", |w| w.says("Couldn't play the file"));
        assert!(w.system.lock().expect("log").is_empty(), "{tag}");
        w.audit(&format!("{tag} not played"));
        w.shot(&format!("{tag}-6-not-played"));
        w.press("Close");
        assert!(!w.dialog(LONG), "{tag}");
        std::fs::remove_dir_all(&folder).expect("cleanup");
    }
}

/// The conversation alone, so a test can send it the shell's events and read what it asked of the shell.
struct Direct {
    area: ChatArea,
    requests: Requests,
    engine: Fake,
}

impl Direct {
    fn ctx<'a>(requests: &'a Requests, engine: &'a Fake, time: f64) -> AreaCtx<'a> {
        AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), requests, engine).with_time(time)
    }

    fn open(engine: &Fake) -> (Harness<'static, Self>, Views) {
        let state = Self {
            area: ChatArea::default(),
            requests: Requests::default(),
            engine: engine.clone(),
        };
        let mut h = Harness::builder()
            .with_size(WIDE)
            .with_max_steps(64)
            .build_ui_state(
                |ui, s: &mut Self| {
                    let ctx = Self::ctx(&s.requests, &s.engine, ui.input(|i| i.time));
                    s.area.background(&ctx);
                    s.area.composer_ui(ui, &ctx);
                    s.area.ui(ui, &ctx);
                },
                state,
            );
        let (views, _) = desktop(&h.ctx, Player::WebView);
        ask(&mut h);
        (h, views)
    }

    fn press(h: &mut Harness<'static, Self>, label: &str) {
        h.get_by_label(label).click();
        h.run_steps(8);
    }

    fn raise(h: &mut Harness<'static, Self>, event: &ShellEvent) {
        let s = h.state_mut();
        let ctx = Self::ctx(&s.requests, &s.engine, 0.0);
        Area::on_event(&mut s.area, event, &ctx);
        h.run_steps(4);
    }
}

fn loads(views: &Views) -> usize {
    let loads = views.take_commands();
    loads
        .iter()
        .filter(|c| matches!(c, Command::Load(..)))
        .count()
}

#[test]
fn another_session_or_folder_drops_the_lookup_the_question_and_the_player() {
    for event in [
        ShellEvent::SessionOpened { id: "s2".into() },
        ShellEvent::WorkspaceOpened("/elsewhere".into()),
    ] {
        // A link the engine has not answered yet.
        let mut engine = Fake::new("/work");
        let held: Arc<Mutex<Vec<EngineReply>>> = Arc::default();
        engine.held = Some(Arc::clone(&held));
        let (mut h, views) = Direct::open(&engine);
        Direct::press(&mut h, "film");
        Direct::raise(&mut h, &event);
        let reply = held.lock().expect("held").pop().expect("asked");
        reply(Ok(
            json!({ "ok": true, "data": engine.file("cut.mp4", None) }).to_string(),
        ));
        h.run_steps(8);
        assert_eq!(loads(&views), 0, "{event:?}: the answer plays nothing");

        // A question about a file outside.
        let engine = Fake::new("/work");
        let (mut h, views) = Direct::open(&engine);
        Direct::press(&mut h, "export");
        let asked = h.state().requests.take_toasts();
        assert!(asked.iter().any(|t| t.title == ASK), "{event:?}");
        h.state().requests.take_dismissed();
        Direct::raise(&mut h, &event);
        assert!(
            h.state()
                .requests
                .take_dismissed()
                .contains(&"chat-media-ask"),
            "{event:?}: the question is taken down"
        );
        assert_eq!(loads(&views), 0);

        // An open player.
        let engine = Fake::new("/work");
        let (mut h, views) = Direct::open(&engine);
        Direct::press(&mut h, "film");
        assert_eq!(loads(&views), 1, "{event:?}: playing");
        Direct::raise(&mut h, &event);
        assert!(
            views
                .take_commands()
                .iter()
                .any(|c| matches!(c, Command::Close(_))),
            "{event:?}: the page is closed"
        );
        assert!(
            h.query_by_role_and_label(Role::Dialog, "cut.mp4").is_none(),
            "{event:?}"
        );
    }
}

#[test]
fn a_link_to_the_engines_own_address_opens_nothing() {
    let mut engine = Fake::new("/work");
    engine.answer = "[engine](http://127.0.0.1:1/api/status)\n\n[other port](http://127.0.0.1:2/a)\n\n\
        [site](https://example.com/docs)";
    let (mut h, _views) = Direct::open(&engine);
    Direct::press(&mut h, "engine");
    assert_eq!(h.state().requests.take_external(), Vec::<String>::new());
    Direct::press(&mut h, "other port");
    Direct::press(&mut h, "site");
    assert_eq!(
        h.state().requests.take_external(),
        ["http://127.0.0.1:2/a", "https://example.com/docs"]
    );
    assert_eq!(engine.bodies("/api/chat/file-link"), Vec::<String>::new());
}
