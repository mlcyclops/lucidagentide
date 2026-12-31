// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The agent-browser pill in the shell, pressed with real pointer and key events: what each button
//! calls, the row it takes above the thread, how long page text is shown, and pictures in both
//! themes.

mod chat_fake;
mod lockdown_off;

use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chat_fake::stream_over;
use egui::accesskit::Role;
use egui::{
    Event, Key, LayerId, Modifiers, MouseWheelSource, MouseWheelUnit, Rect, TouchPhase, Vec2,
    ViewportId, vec2,
};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use lucid_ui::areas::ask_lucid::dock::STORAGE_KEY;
use lucid_ui::areas::chat::ChatArea;
use lucid_ui::areas::chat::agent_browser::{
    AgentBrowser, ask_to_close, set_agent_browser, take_close_asked,
};
use lucid_ui::areas::{
    Area, AreaCtx, AreaId, Engine, EngineCall, EngineError, EngineReply, EngineStream, MemPrefs,
    Method, Requests, StreamCall, UiPrefs as _,
};
use lucid_ui::shell::Shell;
use lucid_ui_kit::audit::audit_harness;

const SIZES: [Vec2; 4] = [
    vec2(940.0, 600.0),
    vec2(1320.0, 860.0),
    vec2(1920.0, 1080.0),
    vec2(2560.0, 1440.0),
];
/// The old main window goes down to 384x340 (main.ts); this shell's own minimum is 940x600.
const SMALL_WINDOW: Vec2 = vec2(420.0, 340.0);
const THEMES: [&str; 2] = ["lucid-dark", "lucid-light"];
const CLOSE: &str = "/api/browser/close";
const CANCEL: &str = "/api/chat/cancel";
/// The pill's height, around the middle of its buttons.
const PILL_HALF: f32 = 18.0;

/// How the engine answers the close call.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum OnClose {
    #[default]
    Done,
    Fail,
    Hold,
}

/// A turn with reply text that still runs: no terminal event.
const RUNNING: &str =
    r#"{"type":"token","text":"Version 4.2 adds **offline mode** and a new export."}"#;

/// Records every POST. A turn's `/api/chat` reply is held, so the turn runs until Stop, or it is
/// `stream`, NDJSON that leaves the turn running unless it ends with a terminal event.
#[derive(Clone, Default)]
struct FakeEngine {
    posts: Arc<Mutex<Vec<(String, String)>>>,
    on_close: OnClose,
    stream: Option<Arc<str>>,
    held: Arc<Mutex<Vec<(String, EngineReply)>>>,
}

impl fmt::Debug for FakeEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FakeEngine")
            .field("on_close", &self.on_close)
            .finish_non_exhaustive()
    }
}

impl FakeEngine {
    fn closing(on_close: OnClose) -> Self {
        Self {
            on_close,
            ..Self::default()
        }
    }

    fn streaming(ndjson: impl Into<Arc<str>>) -> Self {
        Self {
            stream: Some(ndjson.into()),
            ..Self::default()
        }
    }

    fn posted(&self) -> usize {
        self.posts.lock().expect("posts").len()
    }

    /// The paths posted to since `mark`.
    fn since(&self, mark: usize) -> Vec<String> {
        let posts = self.posts.lock().expect("posts");
        posts[mark..].iter().map(|(p, _)| p.clone()).collect()
    }

    fn release(&self, path: &str, result: &Result<(), &str>) {
        let taken = std::mem::take(&mut *self.held.lock().expect("held"));
        for (p, reply) in taken {
            if p == path {
                reply(match result {
                    Ok(()) => Ok(r#"{"ok":true}"#.to_owned()),
                    Err(why) => Err(EngineError::Failed((*why).to_owned())),
                });
            } else {
                self.held.lock().expect("held").push((p, reply));
            }
        }
    }
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        // What the window reads on its own gets no answer.
        if call.method != Method::Post {
            return;
        }
        let body = call.body.unwrap_or_default();
        self.posts
            .lock()
            .expect("posts")
            .push((call.path.clone(), body));
        match (call.path.as_str(), self.on_close) {
            ("/api/chat", _) => match &self.stream {
                Some(stream) => reply(Ok(stream.to_string())),
                None => self.held.lock().expect("held").push((call.path, reply)),
            },
            (CLOSE, OnClose::Fail) => reply(Err(EngineError::Failed("no".into()))),
            (CLOSE, OnClose::Hold) => self.held.lock().expect("held").push((call.path, reply)),
            _ => reply(Ok(r#"{"ok":true}"#.to_owned())),
        }
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        // What a press on another surface may start (Ask Lucid) stays silent.
        if matches!(call, StreamCall::Lines { .. }) {
            return EngineStream::new().0;
        }
        stream_over(self, call)
    }
}

fn shell(engine: &FakeEngine, theme: &str, size: Vec2) -> Harness<'static, Shell> {
    shell_keeping(engine, theme, size, MemPrefs::default())
}

/// [`shell`] over the UI preferences `prefs`.
fn shell_keeping(
    engine: &FakeEngine,
    theme: &str,
    size: Vec2,
    prefs: MemPrefs,
) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(engine.clone())).with_prefs(Box::new(prefs));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        // Real frame times: at kittest's 250 ms step the 50 ms breathing repaint never settles.
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(120)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    h
}

fn page(title: &str, shots: u32) -> AgentBrowser {
    AgentBrowser {
        title: title.to_owned(),
        url: "https://example.com/docs".to_owned(),
        shots,
        stopped: None,
    }
}

fn show<S>(h: &mut Harness<'static, S>, browser: Option<AgentBrowser>) {
    set_agent_browser(&h.ctx, browser);
    h.run();
}

fn rect<S>(h: &Harness<'static, S>, label: &str) -> Rect {
    h.get_by_label(label).rect()
}

/// A real press at the middle of what is labelled `label`: it reaches the topmost widget there.
fn click<S>(h: &mut Harness<'static, S>, label: &str) {
    let at = rect(h, label).center();
    h.hover_at(at);
    h.drag_at(at);
    h.drop_at(at);
    h.run();
}

/// Tabs to what is labelled `label` and presses Enter.
fn tab_enter<S>(h: &mut Harness<'static, S>, label: &str) {
    for _ in 0..200 {
        h.key_press(Key::Tab);
        h.run();
        let found = h.query_by_label(label);
        if found.is_some_and(|n| n.accesskit_node().is_focused()) {
            h.key_press(Key::Enter);
            h.run();
            return;
        }
    }
    panic!("Tab never reached {label:?}");
}

fn start_turn<S>(h: &mut Harness<'static, S>, text: &str) {
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    h.get_by_role(Role::MultilineTextInput).type_text(text);
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

/// The composer offers its Stop only while a turn runs.
fn turn_runs<S>(h: &Harness<'static, S>) -> bool {
    h.query_by_label("Stop").is_some()
}

/// The label of the pill and where it is.
fn pill_label<S>(h: &Harness<'static, S>) -> (String, Rect) {
    let node = h.get_by_label_contains("Agent browser - ");
    let label = node
        .accesskit_node()
        .label()
        .or(node.accesskit_node().value());
    (label.expect("label text"), node.rect())
}

/// The bottom edge of the pill, from its buttons.
fn pill_bottom<S>(h: &Harness<'static, S>) -> f32 {
    rect(h, "Close tab").center().y + PILL_HALF
}

/// Every Copy and Save of the messages in the thread starts under the pill's row.
fn actions_are_under_the_row<S>(h: &Harness<'static, S>, at: &str) {
    let row = pill_bottom(h) + 10.0;
    for label in ["Copy markdown", "Save as .md"] {
        let tops: Vec<f32> = h
            .query_all_by_label(label)
            .map(|n| n.rect().top())
            .collect();
        assert!(!tops.is_empty(), "{at}: no {label}");
        assert!(
            tops.iter().all(|t| *t >= row),
            "{at}: {label} {tops:?} above {row}"
        );
    }
}

/// Every labelled node outside the pill, with its place.
fn thread<S>(h: &Harness<'static, S>) -> Vec<String> {
    h.root()
        .children_recursive()
        .filter_map(|n| {
            let a = n.accesskit_node();
            let text = a.label().or_else(|| a.value())?;
            let pill =
                text.starts_with("Agent browser") || text == "Close tab" || text == "Stop agent";
            (!pill).then(|| format!("{text} {:?}", n.rect()))
        })
        .collect()
}

#[test]
fn each_button_is_on_top_and_makes_its_calls_in_every_layout() {
    for size in SIZES {
        for theme in THEMES {
            let at = format!("{theme} {}x{}", size.x, size.y);
            let engine = FakeEngine::streaming(RUNNING);
            let mut h = shell(&engine, theme, size);
            show(&mut h, Some(page("Example docs", 0)));

            // No turn runs: "Stop agent" only closes the window.
            let mark = engine.posted();
            click(&mut h, "Stop agent");
            assert_eq!(engine.since(mark), [CLOSE], "{at}");

            let report = audit_harness(&h);
            assert!(report.is_clean(), "{at}: {report:?}");

            start_turn(&mut h, "Read the docs page");
            assert!(turn_runs(&h), "{at}");
            let mark = engine.posted();
            click(&mut h, "Close tab");
            assert_eq!(engine.since(mark), [CLOSE], "{at}");
            assert_eq!(engine.posts.lock().expect("posts")[mark].1, "{}", "{at}");
            assert!(turn_runs(&h), "{at}: Close tab leaves the turn");
            actions_are_under_the_row(&h, &at);
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{at}: {report:?}");

            let mark = engine.posted();
            click(&mut h, "Stop agent");
            assert_eq!(engine.since(mark), [CLOSE, CANCEL], "{at}");
            assert!(!turn_runs(&h), "{at}: Stop agent stops the turn");
        }
    }
}

/// What the audit finds, without its numbering.
fn findings<S>(h: &Harness<'static, S>) -> Vec<String> {
    let report = audit_harness(h);
    report.violations.into_iter().map(|v| v.message).collect()
}

/// At 420x340 with the sessions opened over the narrow window's fold, the chat column is about
/// 40px. The shell alone has audit findings there, and the pill adds none.
#[test]
fn in_the_small_window_both_buttons_stay_whole_and_on_top() {
    for theme in THEMES {
        let engine = FakeEngine::default();
        let mut h = shell(&engine, theme, SMALL_WINDOW);
        click(&mut h, "LUCID");
        let without = findings(&h);
        println!("{theme} {SMALL_WINDOW:?}, shell alone: {without:#?}");
        show(&mut h, Some(page("Example docs", 0)));
        assert_eq!(findings(&h), without, "{theme}: nothing from the pill");
        // No room for a label: gone, not cut to nothing.
        assert!(
            h.query_by_label_contains("Agent browser").is_none(),
            "{theme}"
        );
        let (close, stop) = (rect(&h, "Close tab"), rect(&h, "Stop agent"));
        let window = Rect::from_min_size(egui::Pos2::ZERO, SMALL_WINDOW);
        assert!(
            window.contains_rect(close) && window.contains_rect(stop),
            "{theme}"
        );
        assert!(close.bottom() < stop.top(), "{theme}: {close:?} {stop:?}");
        for button in ["Close tab", "Stop agent"] {
            let mark = engine.posted();
            click(&mut h, button);
            assert_eq!(engine.since(mark), [CLOSE], "{theme} {button}");
        }
    }
}

/// The small window folds the sessions panel away, which leaves a usable column: the buttons stand
/// side by side and the label, with no room for letters, is gone.
#[test]
fn in_the_small_window_without_the_sessions_panel_the_buttons_are_side_by_side() {
    let engine = FakeEngine::default();
    let mut h = shell(&engine, "lucid-dark", SMALL_WINDOW);
    let without = findings(&h);
    show(&mut h, Some(page("Example docs", 0)));
    assert_eq!(findings(&h), without, "nothing from the pill");
    let (close, stop) = (rect(&h, "Close tab"), rect(&h, "Stop agent"));
    assert!(close.right() < stop.left(), "{close:?} {stop:?}");
    if let Some(label) = h.query_by_label_contains("Agent browser") {
        assert!(label.rect().width() >= 40.0, "{:?}", label.rect());
    }
    let mark = engine.posted();
    click(&mut h, "Stop agent");
    assert_eq!(engine.since(mark), [CLOSE]);
}

fn focused<S>(h: &Harness<'static, S>, label: &str) -> bool {
    h.query_by_label(label)
        .is_some_and(|n| n.accesskit_node().is_focused())
}

#[test]
fn tab_goes_from_close_tab_to_stop_agent_and_escape_leaves_the_pill() {
    for size in SIZES {
        let engine = FakeEngine::default();
        let mut h = shell(&engine, "lucid-dark", size);
        show(&mut h, Some(page("Example docs", 0)));
        for _ in 0..200 {
            h.key_press(Key::Tab);
            h.run();
            if focused(&h, "Close tab") {
                break;
            }
        }
        assert!(focused(&h, "Close tab"), "{size:?}");
        h.key_press(Key::Tab);
        h.run();
        assert!(focused(&h, "Stop agent"), "{size:?}: next in reading order");

        let mark = engine.posted();
        h.key_press(Key::Escape);
        h.run();
        assert!(
            h.query_by_label("Close tab").is_some(),
            "{size:?}: no overlay"
        );
        assert!(engine.since(mark).is_empty(), "{size:?}");
    }
}

#[test]
fn focus_and_typing_survive_the_pill_coming_and_going() {
    let engine = FakeEngine::default();
    let mut h = shell(&engine, "lucid-dark", SIZES[1]);
    let field_value = |h: &Harness<'static, Shell>| {
        let field = h.get_by_role(Role::MultilineTextInput);
        assert!(
            field.accesskit_node().is_focused(),
            "the message box keeps focus"
        );
        field.value().unwrap_or_default()
    };
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    for (text, browser) in [
        ("ab", None),
        ("cd", Some(page("Example docs", 0))),
        ("ef", None),
    ] {
        show(&mut h, browser);
        h.event(Event::Text(text.to_owned()));
        h.run();
    }
    assert_eq!(field_value(&h), "abcdef");

    // Focus on a button of the pill, then the pill goes: Tab still reaches the message box.
    show(&mut h, Some(page("Example docs", 0)));
    for _ in 0..200 {
        h.key_press(Key::Tab);
        h.run();
        if focused(&h, "Close tab") {
            break;
        }
    }
    assert!(focused(&h, "Close tab"));
    show(&mut h, None);
    let reached = (0..200).any(|_| {
        h.key_press(Key::Tab);
        h.run();
        let field = h.get_by_role(Role::MultilineTextInput);
        field.accesskit_node().is_focused()
    });
    assert!(reached, "the message box is reachable by Tab");
}

#[test]
fn each_button_has_a_name_and_a_tooltip_and_the_label_shows_the_address() {
    let engine = FakeEngine::default();
    let mut h = shell(&engine, "lucid-dark", SIZES[1]);
    show(&mut h, Some(page("Example docs", 0)));
    let (_, label) = pill_label(&h);
    for (at, tip) in [
        (
            h.get_by_role_and_label(Role::Button, "Close tab").rect(),
            "Close the agent's browser window",
        ),
        (
            h.get_by_role_and_label(Role::Button, "Stop agent").rect(),
            "Close the window and stop the agent's turn",
        ),
        (label, "https://example.com/docs"),
    ] {
        h.hover_at(at.center());
        h.run_steps(90);
        assert!(h.query_by_label(tip).is_some(), "{tip}");
    }
}

#[test]
fn both_buttons_work_by_tab_and_enter() {
    for size in [SIZES[0], SIZES[1]] {
        let engine = FakeEngine::default();
        let mut h = shell(&engine, "lucid-dark", size);
        show(&mut h, Some(page("Example docs", 0)));
        start_turn(&mut h, "Read the docs page");

        let mark = engine.posted();
        tab_enter(&mut h, "Close tab");
        assert_eq!(engine.since(mark), [CLOSE]);
        assert!(turn_runs(&h));

        let mark = engine.posted();
        tab_enter(&mut h, "Stop agent");
        assert_eq!(engine.since(mark), [CLOSE, CANCEL]);
        assert!(!turn_runs(&h));
    }
}

/// The composer's own path: a Stop holds what was staged, so it does not send by itself.
#[test]
fn stop_agent_holds_the_staged_prompts() {
    let engine = FakeEngine::default();
    let mut h = shell(&engine, "lucid-dark", SIZES[1]);
    show(&mut h, Some(page("Example docs", 0)));
    start_turn(&mut h, "Read the docs page");
    start_turn(&mut h, "then summarize it");
    h.get_by_label("Queue for next turn").click();
    h.run();
    let mark = engine.posted();
    click(&mut h, "Stop agent");
    h.run_steps(5);
    assert_eq!(engine.since(mark), [CLOSE, CANCEL], "no second /api/chat");
    assert!(
        h.query_by_label("Queued prompt: then summarize it")
            .is_some()
    );
}

/// A real press on the first Save of the thread, with the pill up.
#[test]
fn save_as_md_is_pressed_with_the_pill_up() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("pill-save");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    let stream = include_str!("../../../fixtures/lucid-ui/chat/stream_basic.ndjson");
    let mut area = ChatArea::default();
    area.set_downloads_dir(dir.clone());
    let mut h = direct(area, FakeEngine::streaming(stream), SIZES[0]);
    show(&mut h, Some(page("Example docs", 0)));
    start_turn(&mut h, "What is 2 + 2?");
    actions_are_under_the_row(&h, "direct 940x600");
    let at = h
        .query_all_by_label("Save as .md")
        .map(|n| n.rect())
        .min_by(|a, b| a.top().total_cmp(&b.top()))
        .expect("a Save button")
        .center();
    h.hover_at(at);
    h.drag_at(at);
    h.drop_at(at);
    h.run();
    assert_eq!(
        std::fs::read_dir(&dir).expect("dir").count(),
        1,
        "one file saved"
    );
}

/// A settled reply of `lines` paragraphs `line 000` and on.
fn long_reply(lines: usize) -> String {
    let text: Vec<String> = (0..lines).map(|i| format!("line {i:03}")).collect();
    let token = serde_json::json!({"type": "token", "text": text.join("\n\n")});
    let done = serde_json::json!({"type": "done", "model": "m"});
    format!("{token}\n{done}\n")
}

/// Where the line `label` is.
fn line_top(h: &Harness<'static, Shell>, label: &str) -> f32 {
    h.get_by_label(label).rect().top()
}

#[test]
fn a_thread_at_its_end_stays_there_when_the_row_comes_and_goes() {
    for size in [SIZES[0], SIZES[1]] {
        let engine = FakeEngine::streaming(long_reply(80));
        let mut h = shell(&engine, "lucid-dark", size);
        start_turn(&mut h, "Count");
        h.run_steps(3);
        let end = line_top(&h, "line 079");
        assert!(end > 0.0 && end < size.y, "stuck to the end: {end}");
        show(&mut h, Some(page("Example docs", 0)));
        h.run_steps(3);
        assert!(
            (line_top(&h, "line 079") - end).abs() <= 1.0,
            "{size:?} with the row"
        );
        show(&mut h, None);
        h.run_steps(3);
        assert!(
            (line_top(&h, "line 079") - end).abs() <= 1.0,
            "{size:?} without it"
        );
        // It still follows the end: a lower window takes the last line up with it.
        show(&mut h, Some(page("Example docs", 0)));
        h.set_size(size - vec2(0.0, 40.0));
        h.run_steps(3);
        assert!(
            (line_top(&h, "line 079") - (end - 40.0)).abs() <= 1.5,
            "{size:?} lower: {}",
            line_top(&h, "line 079")
        );
    }
}

#[test]
fn a_thread_scrolled_up_keeps_its_line_where_it_is() {
    for size in [SIZES[0], SIZES[1]] {
        let engine = FakeEngine::streaming(long_reply(80));
        let mut h = shell(&engine, "lucid-dark", size);
        start_turn(&mut h, "Count");
        let pointer = h.get_by_label("line 079").rect().center() - vec2(0.0, 150.0);
        h.hover_at(pointer);
        h.event(Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0.0, 600.0),
            modifiers: Modifiers::NONE,
            phase: TouchPhase::Move,
            source: MouseWheelSource::Wheel,
        });
        h.run();
        h.run_steps(3);
        // The line nearest the pointer.
        let (label, top) = (0..80)
            .map(|i| format!("line {i:03}"))
            .filter_map(|l| {
                let found = h.query_by_label(&l).map(|n| n.rect());
                found.map(|r| (l, r))
            })
            .min_by(|a, b| {
                let off = |r: &Rect| (r.center().y - pointer.y).abs();
                off(&a.1).total_cmp(&off(&b.1))
            })
            .map(|(l, r)| (l, r.top()))
            .expect("a line at the pointer");
        assert!(
            (top - pointer.y).abs() < 40.0,
            "{label} at {top}, {pointer:?}"
        );
        assert!(label != "line 079", "scrolled away from the end");
        show(&mut h, Some(page("Example docs", 0)));
        h.run_steps(3);
        let moved = line_top(&h, &label) - top;
        assert!(moved.abs() <= 1.5, "{size:?}: {label} moved {moved}");
        show(&mut h, None);
        h.run_steps(3);
        let moved = line_top(&h, &label) - top;
        assert!(moved.abs() <= 1.5, "{size:?}: {label} moved {moved}");
    }
}

#[test]
fn none_hides_it_and_the_thread_is_as_before() {
    for size in SIZES {
        let engine = FakeEngine::default();
        let mut h = shell(&engine, "lucid-dark", size);
        let before = thread(&h);
        let field = h.get_by_role(Role::MultilineTextInput).rect();
        assert!(h.query_by_label("Close tab").is_none());
        set_agent_browser(&h.ctx, None);
        show(&mut h, Some(page("Example docs", 0)));
        assert!(h.query_by_label("Close tab").is_some());
        assert_eq!(h.get_by_role(Role::MultilineTextInput).rect(), field);
        show(&mut h, None);
        assert!(h.query_by_label("Close tab").is_none());
        assert!(h.query_by_label("Stop agent").is_none());
        assert!(h.query_by_label_contains("Agent browser").is_none());
        assert_eq!(thread(&h), before);
    }
}

#[test]
fn long_page_text_stays_on_one_line_inside_the_pill() {
    let title = "word\n\u{202e}\t".repeat(750);
    assert!(title.chars().count() >= 5_000);
    for size in SIZES {
        for theme in THEMES {
            let at = format!("{theme} {}x{}", size.x, size.y);
            let engine = FakeEngine::default();
            let mut h = shell(&engine, theme, size);
            show(&mut h, Some(page(&title, 0)));
            let (text, label) = pill_label(&h);
            assert!(!text.contains(['\n', '\t', '\u{202e}']), "{at}: {text:?}");
            assert!(
                text.starts_with("Agent browser - word word ")
                    && text.chars().count() <= "Agent browser - ".len() + 200,
                "{at}: {text:?}"
            );
            assert!(label.height() < 20.0, "{at}: one line, {label:?}");
            let (close, stop) = (rect(&h, "Close tab"), rect(&h, "Stop agent"));
            let pill = Rect::from_x_y_ranges(
                label.left() - 35.0..=stop.right() + 9.0,
                close.center().y - PILL_HALF..=close.center().y + PILL_HALF,
            );
            assert!(pill.width() <= 560.5, "{at}: {pill:?}");
            assert!(
                Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(pill),
                "{at}"
            );
            assert!(
                label.right() < close.left() && close.right() < stop.left(),
                "{at}"
            );
            assert!(
                pill.contains_rect(close) && pill.contains_rect(stop),
                "{at}"
            );
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{at}: {report:?}");
        }
    }
}

#[test]
fn what_was_not_opened_is_named_in_the_label_and_the_tooltip() {
    let engine = FakeEngine::default();
    let mut h = shell(&engine, "lucid-dark", SIZES[1]);
    for stopped in ["nas:8080", "LUCID itself"] {
        h.hover_at(egui::pos2(1.0, 1.0));
        let browser = AgentBrowser {
            stopped: Some(stopped.to_owned()),
            ..page("Example docs", 0)
        };
        show(&mut h, Some(browser));
        let (text, label) = pill_label(&h);
        assert_eq!(text, format!("Agent browser - did not open {stopped}"));
        h.hover_at(label.center());
        h.run_steps(90);
        let tip =
            format!("The page wanted to open {stopped}. LUCID did not open it in this window.");
        assert!(h.query_by_label_contains(&tip).is_some(), "{stopped}");
    }
}

#[test]
fn a_press_is_told_to_the_app_once() {
    let engine = FakeEngine::default();
    let mut h = shell(&engine, "lucid-dark", SIZES[1]);
    show(&mut h, Some(page("Example docs", 0)));
    assert!(!take_close_asked(&h.ctx), "nothing pressed yet");
    for button in ["Close tab", "Stop agent"] {
        click(&mut h, button);
        assert!(take_close_asked(&h.ctx), "{button}");
        assert!(!take_close_asked(&h.ctx), "{button}: once");
    }
    // The app's own tests ask without a press.
    ask_to_close(&h.ctx);
    assert!(take_close_asked(&h.ctx));
    assert!(!take_close_asked(&h.ctx));
    // A press nobody took is forgotten with the window.
    click(&mut h, "Close tab");
    show(&mut h, None);
    assert!(!take_close_asked(&h.ctx));
}

#[test]
fn the_pressed_button_waits_for_its_call() {
    let engine = FakeEngine::closing(OnClose::Hold);
    let mut h = shell(&engine, "lucid-dark", SIZES[1]);
    show(&mut h, Some(page("Example docs", 0)));
    let disabled =
        |h: &Harness<'static, Shell>, label| h.get_by_label(label).accesskit_node().is_disabled();
    let mark = engine.posted();
    click(&mut h, "Close tab");
    assert!(disabled(&h, "Close tab"));
    assert!(!disabled(&h, "Stop agent"));
    click(&mut h, "Close tab");
    assert_eq!(
        engine.since(mark),
        [CLOSE],
        "one call while it is under way"
    );
    // Five seconds with no answer: still waiting, still shown, nothing claimed.
    h.run_steps(300);
    assert!(disabled(&h, "Close tab"));
    assert!(h.query_by_label_contains("Agent browser - ").is_some());
    assert!(h.query_by_label_contains("did not close").is_none());
    engine.release(CLOSE, &Ok(()));
    h.run();
    assert!(!disabled(&h, "Close tab"));
    assert!(h.query_by_label_contains("did not close").is_none());
}

#[test]
fn a_failed_close_says_so() {
    for button in ["Close tab", "Stop agent"] {
        let engine = FakeEngine::closing(OnClose::Fail);
        let mut h = shell(&engine, "lucid-dark", SIZES[0]);
        show(&mut h, Some(page("Example docs", 0)));
        click(&mut h, button);
        h.run();
        for words in [
            "The browser window did not close",
            "Close it with its own X.",
        ] {
            assert!(
                h.query_by_label_contains(words).is_some(),
                "{button}: {words}"
            );
        }
    }
}

/// With the approvals card as tall as it gets, the pill ends above it and the message box.
#[test]
fn it_covers_neither_an_approval_card_nor_the_composer() {
    let command = "echo a long command line\n".repeat(60);
    let ask = serde_json::json!({"type": "permission", "id": "p1", "tool": "bash",
        "detail": command, "exec": true, "program": "sh", "reason": "not on the list",
        "options": [{"optionId": "exec:allow-once", "name": "Allow once (this command)",
            "kind": "allow"}, {"optionId": "exec:deny", "name": "Deny", "kind": "reject"}]});
    let engine = FakeEngine::streaming(ask.to_string());
    let mut h = shell(&engine, "lucid-dark", SIZES[0]);
    show(&mut h, Some(page("Example docs", 0)));
    start_turn(&mut h, "clean the build");
    h.run_steps(5);
    let pill_bottom = pill_bottom(&h);
    for below in [
        rect(&h, "Allow once (this command)"),
        rect(&h, "Deny"),
        h.get_by_role(Role::MultilineTextInput).rect(),
    ] {
        assert!(pill_bottom <= below.top(), "{pill_bottom} over {below:?}");
    }
    // The command block is the top of the card.
    let card = h.get_by_label_contains("echo a long command line").rect();
    assert!(pill_bottom <= card.top(), "{pill_bottom} over {card:?}");
    let mark = engine.posted();
    click(&mut h, "Close tab");
    assert_eq!(engine.since(mark), [CLOSE]);
}

struct Direct {
    area: ChatArea,
    requests: Requests,
    engine: FakeEngine,
}

/// The chat area alone, without the shell around it.
fn direct(area: ChatArea, engine: FakeEngine, size: Vec2) -> Harness<'static, Direct> {
    let state = Direct {
        area,
        requests: Requests::default(),
        engine,
    };
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(120)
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

/// How long until the chat alone asks for its next frame.
fn delay(h: &Harness<'static, Direct>) -> Duration {
    h.output().viewport_output[&ViewportId::ROOT].repaint_delay
}

#[test]
fn with_no_turn_it_asks_for_no_frame_but_the_ring_of_a_new_shot() {
    let mut h = direct(ChatArea::default(), FakeEngine::default(), SIZES[0]);
    // kittest runs with reduced motion unless told otherwise.
    h.ctx.all_styles_mut(|s| s.animation_time = 0.1);
    h.run();
    // First sight, with shots already taken: no ring.
    show(&mut h, Some(page("Example docs", 3)));
    h.run_steps(3);
    assert_eq!(delay(&h), Duration::MAX, "still while no turn runs");

    set_agent_browser(&h.ctx, Some(page("Example docs", 4)));
    h.run_steps(5);
    assert_eq!(delay(&h), Duration::ZERO, "the ring runs at full rate");
    h.run_steps(40);
    assert_eq!(delay(&h), Duration::MAX, "and ends after 0.6 s");

    h.ctx.all_styles_mut(|s| s.animation_time = 0.0);
    set_agent_browser(&h.ctx, Some(page("Example docs", 5)));
    h.run_steps(5);
    assert_eq!(delay(&h), Duration::MAX, "no ring with reduced motion");
}

#[test]
#[ignore = "writes pictures to look at: PILL_PICS=<dir> ... -- --ignored"]
fn pictures() {
    let dir = std::path::PathBuf::from(std::env::var_os("PILL_PICS").expect("PILL_PICS"));
    let title = "Release notes for version 4.2 - Example project documentation";
    for (theme, size, name, browser) in [
        ("lucid-dark", SMALL_WINDOW, "pill-dark-420x340", Some(title)),
        ("lucid-dark", SIZES[0], "pill-dark-940x600", Some(title)),
        ("lucid-dark", SIZES[1], "pill-dark-1320x860", Some(title)),
        ("lucid-light", SIZES[1], "pill-light-1320x860", Some(title)),
        ("lucid-dark", SIZES[1], "before-dark-1320x860", None),
    ] {
        let engine = FakeEngine::streaming(RUNNING);
        let mut h = shell(&engine, theme, size);
        show(&mut h, browser.map(|t| page(t, 0)));
        start_turn(&mut h, "Read the release notes and list what changed");
        h.run();
        let picture = h.render().expect("render");
        picture.save(dir.join(format!("{name}.png"))).expect("save");
    }
}

/// Ask Lucid floating where its window lies over both pill buttons.
const ASK_OVER_THE_PILL: &str = r#"{"v":1,"mode":"floating","minimized":false,"w":420,"hb":320,"fx":260,"fy":0,"fw":760,"fh":400,"fp":true}"#;

/// What is open with the conversation.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Open {
    AskRight,
    AskBottom,
    AskFloating,
    AskOverPill,
    FleetDock,
}

impl Open {
    /// Opens it as the user does: the title bar button, then the panel's own mode button. The
    /// Fleet dock has no button in this shell's rail, so it is opened by navigation.
    fn open(self, h: &mut Harness<'static, Shell>) {
        if self == Self::FleetDock {
            let nav = h.state().nav().open(AreaId::Fleet);
            h.state_mut().set_nav(nav);
            h.run();
        } else {
            click(h, "Ask Lucid");
        }
        match self {
            Self::AskBottom => click(h, "Dock bottom"),
            Self::AskFloating => click(h, "Float"),
            _ => {}
        }
        h.run_steps(30);
    }

    fn close(self, h: &mut Harness<'static, Shell>) {
        let button = if self == Self::FleetDock {
            "Minimize (Esc, agents keep running)"
        } else {
            "Close Ask Lucid"
        };
        click(h, button);
        h.run_steps(30);
    }

    /// Whether it lies over the pill: Ask Lucid (250) and the Fleet dock (55) are above the
    /// conversation in `docs/UX-REVIEW.md` section 3, where their windows reach it.
    fn covers(self, size: Vec2) -> bool {
        match self {
            Self::AskOverPill => true,
            Self::AskFloating | Self::FleetDock => size == SIZES[0],
            Self::AskRight | Self::AskBottom => false,
        }
    }
}

/// The shell with `open` over or beside the pill, and what the audit finds there without it.
fn beside(
    open: Open,
    engine: &FakeEngine,
    theme: &str,
    size: Vec2,
) -> (Harness<'static, Shell>, Vec<String>) {
    let prefs = MemPrefs::default();
    if open == Open::AskOverPill {
        prefs.set(STORAGE_KEY, ASK_OVER_THE_PILL).expect("seed");
    }
    let mut h = shell_keeping(engine, theme, size, prefs);
    open.open(&mut h);
    let without = findings(&h);
    show(&mut h, Some(page("Example docs", 0)));
    h.run_steps(3);
    (h, without)
}

fn closes(engine: &FakeEngine, mark: usize) -> usize {
    engine.since(mark).iter().filter(|p| *p == CLOSE).count()
}

/// Presses `button` where it shows: how many close calls that made.
fn pressed(h: &mut Harness<'static, Shell>, engine: &FakeEngine, button: &str) -> usize {
    let mark = engine.posted();
    click(h, button);
    closes(engine, mark)
}

#[test]
fn with_other_surfaces_open_a_press_goes_to_what_lies_on_top() {
    use Open::{AskBottom, AskFloating, AskOverPill, AskRight, FleetDock};
    for size in [SIZES[0], SIZES[1]] {
        for theme in THEMES {
            for open in [AskRight, AskBottom, AskFloating, AskOverPill, FleetDock] {
                for button in ["Close tab", "Stop agent"] {
                    let at = format!("{open:?} {theme} {}x{} {button}", size.x, size.y);
                    let engine = FakeEngine::default();
                    let (mut h, without) = beside(open, &engine, theme, size);
                    let found = rect(&h, button);
                    let window = Rect::from_min_size(egui::Pos2::ZERO, size);
                    assert!(window.contains_rect(found), "{at}: {found:?}");
                    // A button under a surface overlaps that surface's buttons by design.
                    let mut with = findings(&h);
                    if open.covers(size) {
                        with.retain(|f| {
                            !f.contains("\"Close tab\"") && !f.contains("\"Stop agent\"")
                        });
                    }
                    let new: Vec<_> = with.iter().filter(|f| !without.contains(f)).collect();
                    assert!(new.is_empty(), "{at}: {new:?}");

                    let top = h.ctx.layer_id_at(found.center());
                    let under = top != Some(LayerId::background());
                    assert_eq!(under, open.covers(size), "{at}: {top:?}");
                    let expected = usize::from(!open.covers(size));
                    assert_eq!(pressed(&mut h, &engine, button), expected, "{at}");
                    // A press on the surface may have opened another one over the pill.
                    if open.covers(size) {
                        h = beside(open, &engine, theme, size).0;
                    }
                    open.close(&mut h);
                    assert_eq!(pressed(&mut h, &engine, button), 1, "{at}: closed again");
                }
            }
        }
    }
}

/// Ask Lucid docked at the right takes its own room, so nothing lies over the pill and both
/// buttons take their press.
#[test]
fn docked_right_ask_lucid_leaves_both_buttons_pressable() {
    for size in [SIZES[0], SIZES[1]] {
        for button in ["Close tab", "Stop agent"] {
            let engine = FakeEngine::default();
            let (mut h, _) = beside(Open::AskRight, &engine, "lucid-dark", size);
            assert_eq!(pressed(&mut h, &engine, button), 1, "{size:?} {button}");
        }
    }
}

/// A toast (here the one for a window that did not close) goes below the pill's row, at every size.
#[test]
fn no_toast_lies_over_the_pills_buttons() {
    for size in SIZES {
        let engine = FakeEngine {
            on_close: OnClose::Fail,
            ..FakeEngine::default()
        };
        let mut h = shell(&engine, "lucid-dark", size);
        show(&mut h, Some(page("Example docs", 0)));
        click(&mut h, "Close tab");
        h.run_steps(8);
        assert!(
            h.query_by_label("The browser window did not close")
                .is_some(),
            "{size:?}"
        );
        for button in ["Close tab", "Stop agent"] {
            let at = rect(&h, button).center();
            let top = h.ctx.layer_id_at(at).map(|l| l.order);
            assert_ne!(top, Some(egui::Order::Tooltip), "{button} at {size:?}");
        }
    }
}
