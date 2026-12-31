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

use chat_fake::stream_over;
use egui::accesskit::Role;
use egui::{Key, PointerButton, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::preview::{Desktop, PathCall};
use lucid_ui::areas::{Engine, EngineCall, EngineError, EngineReply, EngineStream, StreamCall};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;
use lucid_webview::views::{Command, Source, Views};
use serde_json::{Value, json};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
const ASK: &str = "Play a file outside this workspace?";
/// A name long enough that the dialog's title has to be cut.
const LONG: &str = "a-very-long-recording-name-of-the-city-walk-from-the-harbour-to-the-old-town-hall-take-seven-final-cut.mp4";

const ANSWER: &str = "[notes](docs/notes.md)\n\n[source](src/app.ts)\n\n[film](cut.mp4)\n\n\
    [sound](theme.mp3)\n\n[export](file:///exports/city.mp4)\n\n[gone](gone.md)\n\n\
    [share](//host/share/x.md)\n\n[script](javascript:alert(1))\n\n[top](#top)\n\n[broken](broken.md)";

/// The engine: the answer with its links, and for each file link what `file` says.
#[derive(Clone)]
struct Fake {
    /// Path and body of every call these tests are about.
    calls: Arc<Mutex<Vec<(String, String)>>>,
    /// The replies to `/api/chat/file-link`, when the test answers them itself.
    held: Option<Arc<Mutex<Vec<EngineReply>>>>,
    /// Where `theme.mp3` and `cut.mp4` are.
    folder: String,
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
        }
    }

    fn file(&self, href: &str) -> Value {
        let at = |name: &str| format!("{}/{name}", self.folder);
        match href {
            "docs/notes.md" => json!({ "path": at("docs/notes.md"), "preview": true }),
            "src/app.ts" => json!({ "path": at("src/app.ts"), "preview": false }),
            "cut.mp4" => json!({ "path": at("cut.mp4"), "media": "video/mp4", "outside": false }),
            "theme.mp3" => {
                json!({ "path": at("theme.mp3"), "media": "audio/mpeg", "outside": false })
            }
            "file%3A///exports/city.mp4" => {
                json!({ "path": format!("/exports/{LONG}"), "media": "video/mp4", "outside": true })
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
                json!({ "type": "done", "text": ANSWER })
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
                reply(Ok(
                    json!({ "ok": true, "data": self.file(href) }).to_string()
                ));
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

/// The window with the answer and its links on screen.
fn window(engine: &Fake, theme: &str, size: Vec2, player: Player) -> Window {
    let mut shell = Shell::new(Box::new(engine.clone()));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .with_max_steps(64)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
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
    .install(&h.ctx);
    h.run();
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    h.get_by_role(Role::MultilineTextInput).type_text("links");
    h.run();
    h.key_press(Key::Enter);
    h.run();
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

    fn says(&self, text: &str) -> bool {
        self.h.query_all_by_label_contains(text).next().is_some()
    }

    fn dialog(&self, name: &str) -> bool {
        self.h.query_by_role_and_label(Role::Dialog, name).is_some()
    }

    /// The addresses the web view was told to load, and how many pages were closed since the last look.
    fn pages(&self) -> (Vec<String>, usize) {
        let mut loaded = Vec::new();
        let mut closed = 0;
        for command in self.views.take_commands() {
            match command {
                Command::Load(_, Source::Remote { url, sandbox }) => {
                    assert_eq!(sandbox, "", "a media page gets no grant");
                    loaded.push(url);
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
    w.press("notes");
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
    let engine = Fake::new("/work");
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
    assert_eq!(
        loaded,
        [format!(
            "http://127.0.0.1:1/api/chat/media?href=file%253A%2F%2F%2Fexports%2Fcity.mp4\
             &path=%2Fexports%2F{LONG}&outside=yes&t=tok"
        )]
    );
    w.h.key_press(Key::Escape);
    w.settle();
    assert!(!w.dialog(LONG));
    assert_eq!(w.pages(), (Vec::new(), 1), "the sound stops with the page");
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
    let answer = |href| Ok(json!({ "ok": true, "data": engine.file(href) }).to_string());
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

/// A folder with a real `cut.mp4`, as its own path names it.
#[cfg(unix)]
fn media_folder(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("lucid-links-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("folder");
    std::fs::write(dir.join("cut.mp4"), b"x").expect("file");
    let real = std::fs::canonicalize(&dir).expect("real folder");
    real.to_str()
        .expect("utf-8")
        .trim_start_matches(r"\\?\")
        .replace('\\', "/")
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
    w.press("Open in system player");
    assert_eq!(
        *w.system.lock().expect("log"),
        [format!("{folder}/cut.mp4")]
    );
    assert!(!w.dialog("cut.mp4"));

    // What the path leads to is no longer the file that was shown.
    std::fs::remove_file(format!("{folder}/cut.mp4")).expect("remove");
    std::os::unix::fs::symlink("/bin/sh", format!("{folder}/cut.mp4")).expect("link");
    w.press("film");
    w.press("Open in system player");
    assert!(w.says("Couldn't play the file"));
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
        let engine = Fake::new("/work");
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
        // There is no such file on this machine, so the system is handed nothing.
        w.press("Open in system player");
        assert!(w.says("Couldn't play the file"), "{tag}");
        w.audit(&format!("{tag} not played"));
        w.shot(&format!("{tag}-6-not-played"));
        w.press("Close");
        assert!(!w.dialog(LONG), "{tag}");
    }
}
