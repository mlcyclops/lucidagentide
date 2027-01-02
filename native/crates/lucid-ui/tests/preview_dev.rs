// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a developer builds, in the Preview: a server on this computer, Pick element, mute and
//! capture frames. The test plays the engine and the host of the web views.

mod preview_fake;

use base64::Engine as _;
use egui::{Key, Modifiers, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lucid_ui::areas::fleet::MainMoved;
use lucid_ui::areas::preview::{PickedElement, set_engine_port};
use lucid_ui::areas::{Area, AreaCtx, ShellEvent};
use lucid_ui_kit::audit::audit_harness;
use lucid_webview::message;
use lucid_webview::views::{Command, Event, Source, ViewId, Views};
use preview_fake::{State, WIDE, agent, click, has, open, with_web};
use serde_json::{Value, json};

type Panel = Harness<'static, State>;

const OWN_ORIGIN: &str = "allow-scripts allow-same-origin allow-forms allow-modals";

fn ok(data: &Value) -> String {
    json!({"ok": true, "data": data}).to_string()
}

fn answer(h: &Panel, start: &'static str, body: String) {
    let mut says = h.state().engine.says.lock().expect("says");
    says.retain(|(s, _)| *s != start);
    says.push((start, body));
}

/// A panel whose engine says that nothing is locked, the address is allowed and a server answers.
fn dev(theme: &str, size: Vec2) -> Panel {
    let h = with_web(theme, size);
    answer(&h, "/api/asksage", ok(&json!({"only": false})));
    answer(&h, "/api/managed", ok(&json!({"asksageOnly": false})));
    answer(
        &h,
        "/api/preview/egress-check?",
        ok(&json!({"allow": true})),
    );
    answer(
        &h,
        "/api/preview/probe?",
        ok(&json!({"resolves": true, "kind": "remote", "status": 200, "bytes": 90})),
    );
    h
}

fn views(h: &Panel) -> Views {
    h.state().views.clone().expect("web views")
}

fn commands(h: &Panel) -> Vec<Command> {
    views(h).take_commands()
}

fn loads(commands: &[Command]) -> Vec<(ViewId, Source)> {
    commands
        .iter()
        .filter_map(|c| match c {
            Command::Load(id, source) => Some((*id, source.clone())),
            _ => None,
        })
        .collect()
}

fn calls(commands: &[Command], key: &str) -> Vec<Value> {
    commands
        .iter()
        .filter_map(|c| match c {
            Command::Call(_, call) => call.get(key).cloned(),
            _ => None,
        })
        .collect()
}

fn page(h: &mut Panel, id: ViewId, event: Event) {
    views(h).push(id, event);
    h.run_steps(3);
}

fn says(h: &mut Panel, id: ViewId, body: &Value) {
    let message = message::parse(&body.to_string()).expect("a message");
    page(h, id, Event::Message(message));
}

fn remote(h: &Panel) -> Vec<(String, &'static str)> {
    loads(&commands(h))
        .into_iter()
        .filter_map(|(_, s)| match s {
            Source::Remote { url, sandbox } => Some((url, sandbox)),
            _ => None,
        })
        .collect()
}

fn probes(h: &Panel) -> usize {
    let calls = h.state().engine.calls.lock().expect("calls");
    calls
        .iter()
        .filter(|p| p.starts_with("/api/preview/probe?"))
        .count()
}

fn toast(h: &Panel) -> (String, String) {
    let t = h.state().toasts.last().expect("a toast");
    (t.title.clone(), t.desc.clone())
}

#[test]
fn a_server_on_this_computer_opens_with_an_origin_of_its_own() {
    let mut h = dev("lucid-dark", WIDE);
    open(&mut h, "http://localhost:5173");
    h.run_steps(3);
    assert_eq!(
        remote(&h),
        [("http://localhost:5173/".to_owned(), OWN_ORIGIN)]
    );
    open(&mut h, "http://[::1]:5174/app");
    h.run_steps(3);
    assert_eq!(
        remote(&h),
        [("http://localhost:5174/app".to_owned(), OWN_ORIGIN)]
    );
}

#[test]
fn what_may_not_open_starts_no_page_and_asks_no_server() {
    let cases: &[(&str, &str, &str, &str)] = &[
        // typed, path the engine answers otherwise, its answer, what the panel says
        (
            "http://192.168.1.4:5173",
            "",
            "",
            "not approved for preview",
        ),
        (
            "http://localhost.evil.example:5173",
            "",
            "",
            "not approved for preview",
        ),
        (
            "http://localhost:5319",
            "",
            "",
            "that port belongs to LUCID",
        ),
        (
            "http://127.0.0.1:47100",
            "",
            "",
            "that port belongs to LUCID",
        ),
        (
            "http://127.0.0.1:6123",
            "",
            "",
            "that port belongs to LUCID",
        ),
        (
            "http://localhost:5173",
            "/api/asksage",
            r#"{"ok":true,"data":{"only":true}}"#,
            "CUI lockdown is on",
        ),
        (
            "http://localhost:5173",
            "/api/managed",
            r#"{"ok":true,"data":{"asksageOnly":true}}"#,
            "CUI lockdown is on",
        ),
        (
            "http://localhost:5173",
            "/api/managed",
            r#"{"ok":false}"#,
            "lockdown settings could not be read",
        ),
        (
            "http://localhost:5173",
            "/api/preview/egress-check?",
            r#"{"ok":true,"data":{"allow":false}}"#,
            "not approved for preview",
        ),
    ];
    for (typed, path, body, said) in cases {
        let mut h = dev("lucid-dark", WIDE);
        set_engine_port(&h.ctx, 6123);
        if !path.is_empty() {
            let mut says = h.state().engine.says.lock().expect("says");
            says.retain(|(s, _)| s != path);
            drop(says);
            h.state().engine.says.lock().expect("says").push((
                Box::leak((*path).to_owned().into_boxed_str()),
                (*body).to_owned(),
            ));
        }
        open(&mut h, typed);
        h.run_steps(5);
        assert!(has(&h, said), "{typed} {body}: expected {said}");
        assert_eq!(remote(&h), [], "{typed} {body}");
    }
}

#[test]
fn a_server_that_is_not_up_is_asked_again_then_said_and_reload_finds_it() {
    let mut h = dev("lucid-dark", WIDE);
    answer(
        &h,
        "/api/preview/probe?",
        ok(&json!({"resolves": false, "error": "connection refused or timed out"})),
    );
    open(&mut h, "http://localhost:5173");
    h.run_steps(40);
    assert_eq!(probes(&h), 6, "once and five retries");
    assert!(has(
        &h,
        "connection refused or timed out. Start the server, then press Reload."
    ));
    assert_eq!(remote(&h), []);

    answer(
        &h,
        "/api/preview/probe?",
        ok(&json!({"resolves": true, "kind": "remote", "status": 200})),
    );
    click(&mut h, "Reload");
    h.run_steps(3);
    assert_eq!(remote(&h).len(), 1);
}

/// Calls that reach out for an address: the egress check and the probe.
fn asked_about(h: &Panel) -> Vec<String> {
    let calls = h.state().engine.calls.lock().expect("calls");
    calls
        .iter()
        .filter(|p| {
            p.starts_with("/api/preview/probe?") || p.starts_with("/api/preview/egress-check?")
        })
        .cloned()
        .collect()
}

fn shows_nothing_of(h: &Panel) {
    let loaded = loads(&commands(h));
    assert_eq!(loaded, [], "nothing loads before the press");
    assert_eq!(asked_about(h), Vec::<String>::new(), "nothing is asked");
}

#[test]
fn the_agents_local_server_waits_for_the_users_press() {
    let mut h = dev("lucid-dark", WIDE);
    agent(&mut h, "http://127.0.0.1:8000/app");
    h.run_steps(5);
    click(&mut h, "Agent");
    h.run_steps(3);
    assert!(has(&h, "can use the network"), "the question says so");
    // The agent's own tools do not get past it either.
    h.state()
        .engine
        .commands
        .lock()
        .expect("commands")
        .push_back(json!({"id": "i1", "command": {"what": "title"}}));
    h.run_steps(40);
    shows_nothing_of(&h);

    click(&mut h, "Open http://127.0.0.1:8000");
    h.run_steps(5);
    assert_eq!(
        remote(&h),
        [("http://127.0.0.1:8000/app".to_owned(), OWN_ORIGIN)]
    );

    // The same origin is remembered, another asks again, and a new conversation forgets.
    agent(&mut h, "http://127.0.0.1:8000/other");
    h.run_steps(5);
    assert_eq!(remote(&h).len(), 1, "remembered");
    agent(&mut h, "http://localhost:8001");
    h.run_steps(5);
    assert_eq!(loads(&commands(&h)), [], "another origin");
    assert!(has(&h, "Open http://localhost:8001"));

    let s = h.state_mut();
    let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
    s.area.on_event(&ShellEvent::SessionReset, &ctx);
    agent(&mut h, "http://127.0.0.1:8000/app");
    h.run_steps(5);
    click(&mut h, "Agent");
    assert_eq!(loads(&commands(&h)), [], "a new conversation");
    assert!(has(&h, "Open http://127.0.0.1:8000"));

    // Opening another conversation that already exists forgets too.
    click(&mut h, "Open http://127.0.0.1:8000");
    h.run_steps(5);
    commands(&h);
    let s = h.state_mut();
    let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
    s.area.on_event(
        &ShellEvent::SessionOpened {
            id: "older".to_owned(),
        },
        &ctx,
    );
    agent(&mut h, "http://127.0.0.1:8000/again");
    h.run_steps(5);
    assert_eq!(loads(&commands(&h)), [], "another conversation");
    assert!(has(&h, "Open http://127.0.0.1:8000"));
}

/// Another folder starts a new conversation, and so does a takeover in the Agents rail. It has to ask again: for a new
/// address of the agent's, and for the page that was put away and loads again when its tab shows.
#[test]
fn another_folder_forgets_what_the_agent_may_open() {
    forgets_after(&ShellEvent::WorkspaceOpened("/other".into()));
    forgets_after(&ShellEvent::of(MainMoved));
}

fn forgets_after(event: &ShellEvent) {
    let mut h = dev("lucid-dark", WIDE);
    let moves = |h: &mut Panel| {
        let s = h.state_mut();
        let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
        s.area.on_event(event, &ctx);
    };
    agent(&mut h, "http://127.0.0.1:8000/app");
    h.run_steps(5);
    click(&mut h, "Agent");
    click(&mut h, "Open http://127.0.0.1:8000");
    h.run_steps(5);
    let id = loads(&commands(&h)).last().expect("loaded").0;

    click(&mut h, "Yours");
    page(&mut h, id, Event::Closed);
    moves(&mut h);
    click(&mut h, "Agent");
    h.run_steps(5);
    assert_eq!(loads(&commands(&h)), [], "the page that was put away");
    click(&mut h, "Open http://127.0.0.1:8000");
    h.run_steps(5);
    assert_eq!(remote(&h).len(), 1, "allowed in this conversation");

    moves(&mut h);
    agent(&mut h, "http://127.0.0.1:8000/again");
    h.run_steps(5);
    assert_eq!(loads(&commands(&h)), [], "a new conversation");
    assert!(has(&h, "Open http://127.0.0.1:8000"), "asked again");
}

/// The button went down on one server's name. The agent names another before it comes up.
#[test]
fn a_press_on_one_server_does_not_open_the_next() {
    let mut h = dev("lucid-dark", WIDE);
    agent(&mut h, "http://localhost:8000");
    h.run_steps(5);
    click(&mut h, "Agent");
    h.run_steps(3);
    let at = h.get_by_label("Open http://localhost:8000").rect().center();
    h.hover_at(at);
    h.run_steps(1);
    h.drag_at(at);
    agent(&mut h, "http://localhost:8001");
    let next = h.get_by_label("Open http://localhost:8001").rect();
    assert!(next.contains(at), "the new button is under the pointer");
    h.drop_at(at);
    h.run_steps(5);
    assert_eq!(remote(&h), [], "nothing was agreed to");
    // A whole press opens it.
    h.hover_at(at);
    h.run_steps(1);
    h.drag_at(at);
    h.run_steps(1);
    h.drop_at(at);
    h.run_steps(5);
    assert_eq!(
        remote(&h),
        [("http://localhost:8001/".to_owned(), OWN_ORIGIN)]
    );
}

#[test]
fn every_way_the_agent_names_this_computer_loads_nothing() {
    for target in [
        "https://localhost:8443",
        "https://127.0.0.1:8443",
        "https://[::1]:8443",
        "https://127.1:8443",
        "https://2130706433/",
        "https://[::ffff:127.0.0.1]/",
        "https://0.0.0.0:8443",
        "https://localhost.:8443",
        "https://app.localhost/",
        "http://127.0.0.1.nip.io:8000",
    ] {
        let mut h = dev("lucid-dark", WIDE);
        answer(
            &h,
            "/api/preview/egress-check?",
            ok(&json!({"allow": true})),
        );
        agent(&mut h, target);
        h.run_steps(8);
        click(&mut h, "Agent");
        h.run_steps(5);
        assert_eq!(loads(&commands(&h)), [], "{target}");
    }
}

#[test]
fn the_users_own_server_says_that_it_can_use_the_network() {
    let mut h = dev("lucid-dark", WIDE);
    open(&mut h, "http://localhost:5173");
    h.run_steps(5);
    assert_eq!(remote(&h).len(), 1, "no question for the user's own");
    assert!(has(&h, "can use the network"));
}

#[test]
fn lockdown_turned_on_closes_an_open_local_server() {
    let mut h = dev("lucid-dark", WIDE);
    open(&mut h, "http://localhost:5173");
    h.run_steps(5);
    commands(&h);
    answer(&h, "/api/managed", ok(&json!({"asksageOnly": true})));
    h.run_steps(40);
    assert!(
        commands(&h).iter().any(|c| matches!(c, Command::Close(_))),
        "the page is closed"
    );
    assert!(has(&h, "CUI lockdown is on"));
}

/// The agent has offered a file, so its server's page waits behind the tab to be replaced, and still runs.
#[test]
fn lockdown_closes_a_local_server_that_waits_to_be_replaced() {
    let mut h = dev("lucid-dark", WIDE);
    agent(&mut h, "http://127.0.0.1:8000/app");
    h.run_steps(5);
    click(&mut h, "Agent");
    click(&mut h, "Open http://127.0.0.1:8000");
    h.run_steps(5);
    let id = loads(&commands(&h)).last().expect("loaded").0;
    click(&mut h, "Yours");
    agent(&mut h, "/tmp/page.html");
    h.run_steps(5);
    let before = commands(&h);
    assert!(!before.contains(&Command::Close(id)), "it is kept");
    answer(&h, "/api/managed", ok(&json!({"asksageOnly": true})));
    h.run_steps(40);
    assert!(commands(&h).contains(&Command::Close(id)));
    // The file is still there to be shown.
    click(&mut h, "Agent");
    h.run_steps(5);
    assert_eq!(loads(&commands(&h)).len(), 1);
}

/// Opens a served page whose bridge is there, and returns its view.
fn served(h: &mut Panel) -> ViewId {
    open(h, "/tmp/page.html");
    let id = loads(&commands(h)).last().expect("loaded").0;
    page(h, id, Event::Loaded);
    commands(h);
    id
}

/// Answers the last question put to the page.
fn replies(h: &mut Panel, id: ViewId, result: &Value) -> Value {
    let posted = calls(&commands(h), "post");
    let asked = posted
        .iter()
        .rev()
        .find(|m| m["__lucid"] == "inspect")
        .expect("a question to the page");
    let command = asked["cmd"].clone();
    says(
        h,
        id,
        &json!({"__lucid": "inspect-result", "id": asked["id"], "result": result}),
    );
    command
}

fn armed(h: &mut Panel) -> ViewId {
    let id = served(h);
    click(h, "Pick");
    let command = replies(h, id, &json!({"ok": true, "picking": true}));
    assert_eq!(command, json!({"pick": "start"}), "Pick arms the page");
    id
}

fn picture() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_fn(800, 600, |x, y| {
        let shade = |v: u32| u8::try_from(v).expect("a byte");
        image::Rgb([shade(x / 4), shade(y / 3), 160])
    })
    .write_to(&mut out, image::ImageFormat::Png)
    .expect("png");
    out.into_inner()
}

/// The page reports a click, and the host photographs the view.
fn choose(h: &mut Panel, id: ViewId) {
    says(
        h,
        id,
        &json!({"__lucid": "pick-select",
        "detail": {"selector": "#go", "unique": true, "tag": "button", "label": "button#go",
                   "text": "Run", "html": "<button id=\"go\">Run</button>", "htmlChars": 29,
                   "rect": {"x": 10, "y": 10, "w": 100, "h": 30}},
        "shown": {"x": 10, "y": 10, "w": 100, "h": 30, "vw": 400}}),
    );
    assert!(
        commands(h).contains(&Command::Shot(id)),
        "a photograph is asked for"
    );
    page(h, id, Event::Shot(Ok(picture())));
    // The picture is cut on a thread of its own.
    for _ in 0..400 {
        if has(h, "Picked element") {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run_steps(1);
    }
    panic!("no card");
}

/// The picked elements the panel raised.
fn raised(h: &Panel) -> Vec<PickedElement> {
    #[derive(Debug, Default)]
    struct Chat(Vec<PickedElement>);
    impl Area for Chat {
        fn id(&self) -> lucid_ui::areas::AreaId {
            lucid_ui::areas::AreaId::Chat
        }
        fn ui(&mut self, _: &mut egui::Ui, _: &AreaCtx<'_>) {}
        fn on_event(&mut self, event: &ShellEvent, _: &AreaCtx<'_>) {
            self.0.extend(event.get::<PickedElement>().cloned());
        }
    }
    let s = h.state();
    let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
    let mut chat = Chat::default();
    for event in s.requests.take_events() {
        chat.on_event(&event, &ctx);
    }
    chat.0
}

#[test]
fn a_picked_element_goes_to_the_composer_with_note_and_picture() {
    let mut h = dev("lucid-dark", WIDE);
    let id = armed(&mut h);
    assert!(has(
        &h,
        "Click an element to pick it, or use the arrow keys and Enter. Esc stops."
    ));
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    let posted = calls(&commands(&h), "post");
    assert!(
        posted
            .iter()
            .any(|m| m["cmd"] == json!({"pick": "move", "dir": "next"})),
        "{posted:?}"
    );

    choose(&mut h, id);
    assert!(has(&h, "Picked element"));
    assert!(has(&h, "Screenshot of the picked element"));
    h.get_by_label("Note for the agent (optional)")
        .type_text("make it blue");
    h.run_steps(2);
    click(&mut h, "Attach to chat");
    let got = raised(&h);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].file_name, "picked-element-1.md");
    assert_eq!(got[0].selector, "#go");
    let doc = String::from_utf8(got[0].document.to_vec()).expect("text");
    for part in [
        "Page: /tmp/page.html",
        "Selector: `#go`",
        "make it blue",
        "attached as an image (picked-element-1.png)",
        "<button id=\"go\">Run</button>",
    ] {
        assert!(doc.contains(part), "{part}: {doc}");
    }
    let (name, png) = got[0].shot.as_ref().expect("a picture");
    assert_eq!(name, "picked-element-1.png");
    let png = image::load_from_memory(png).expect("png");
    assert_eq!(
        (png.width(), png.height()),
        (200, 60),
        "the element at the picture's scale"
    );
    assert_eq!(toast(&h).0, "Element added to the composer");
    // Pick stays on; Esc stops it.
    assert!(has(&h, "Esc stops."));
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(!has(&h, "Esc stops."));
    assert_eq!(
        calls(&commands(&h), "pick"),
        [json!(true), json!(false)],
        "hovering again after the card, then off"
    );
}

#[test]
fn escape_closes_the_card_first_and_the_shortcut_toggles() {
    let mut h = dev("lucid-dark", WIDE);
    let id = served(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::C);
    h.run_steps(3);
    replies(&mut h, id, &json!({"ok": true}));
    choose(&mut h, id);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(!has(&h, "Attach to chat") && has(&h, "Esc stops."));
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::C);
    h.run_steps(3);
    assert!(!has(&h, "Esc stops."));
    assert_eq!(raised(&h), []);
}

#[test]
fn pick_says_why_it_cannot_and_a_forged_pick_is_ignored() {
    let mut h = dev("lucid-dark", WIDE);
    click(&mut h, "Pick");
    assert_eq!(toast(&h).0, "Nothing to pick from");
    // A toast lies over the panel's buttons for a while: a panel of its own each.
    let mut h = dev("lucid-dark", WIDE);
    open(&mut h, "/tmp/chart.png");
    click(&mut h, "Pick");
    assert_eq!(toast(&h).0, "This page cannot be picked");

    let mut h = dev("lucid-dark", WIDE);
    let id = served(&mut h);
    // Not armed: what a page says about a pick is nothing.
    says(
        &mut h,
        id,
        &json!({"__lucid": "pick-select", "detail": {"selector": "#x"}, "shown": {}}),
    );
    assert!(!commands(&h).contains(&Command::Shot(id)) && !has(&h, "Picked element"));
    // A page that never answers.
    click(&mut h, "Pick");
    h.run_steps(10);
    assert_eq!(toast(&h).0, "This page cannot be picked");
    assert!(!has(&h, "Esc stops."));
}

#[test]
fn mute_reaches_every_page_and_the_ones_opened_later() {
    let mut h = dev("lucid-dark", WIDE);
    served(&mut h);
    click(&mut h, "Mute the preview");
    assert_eq!(calls(&commands(&h), "mute"), [json!(true)]);
    open(&mut h, "http://localhost:5173");
    h.run_steps(3);
    assert_eq!(calls(&commands(&h), "mute"), [json!(true)], "the new page");
    click(&mut h, "Mute the preview");
    assert_eq!(calls(&commands(&h), "mute"), [json!(false)]);
}

/// Sixty frames of a canvas that moves.
fn frames(plan: &Value) -> Value {
    let frames: Vec<Value> = plan["plan"]
        .as_array()
        .expect("a plan")
        .iter()
        .map(|f| {
            let shade = u8::try_from(f["tMs"].as_u64().expect("time") / 33 % 250).expect("a byte");
            let mut png = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(8, 8, image::Rgba([shade, 10, 10, 255]))
                .write_to(&mut png, image::ImageFormat::Png)
                .expect("png");
            let data = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
            json!({"index": f["index"], "tMs": f["tMs"], "dataUrl": format!("data:image/png;base64,{data}")})
        })
        .collect();
    json!({"ok": true, "driven": true, "width": 8, "height": 8, "frames": frames})
}

fn capture(h: &mut Panel, id: ViewId) {
    click(h, "More preview actions");
    h.get_by_label_contains("Capture frames").click();
    h.run_steps(3);
    let ping = replies(h, id, &json!({"title": "scene"}));
    assert_eq!(ping, json!({"what": "title"}), "the bridge is pinged first");
}

fn pass(h: &mut Panel, id: ViewId) -> usize {
    let posted = calls(&commands(h), "post");
    let asked = posted
        .iter()
        .rev()
        .find(|m| m["cmd"]["capture"] == true)
        .expect("a capture command");
    let n = asked["cmd"]["plan"].as_array().expect("plan").len();
    says(
        h,
        id,
        &json!({"__lucid": "inspect-result", "id": asked["id"], "result": frames(&asked["cmd"])}),
    );
    n
}

/// Waits for the thread that judges.
fn judged(h: &mut Panel, title: &str) {
    for _ in 0..400 {
        h.run_steps(1);
        if h.state().toasts.last().is_some_and(|t| t.title == title) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!(
        "no toast {title}: {:?}",
        h.state().toasts.last().map(|t| (&t.title, &t.desc))
    );
}

#[test]
fn capture_frames_stores_a_baseline_and_compares_the_next_run() {
    let mut h = dev("lucid-dark", WIDE);
    let id = served(&mut h);
    capture(&mut h, id);
    assert_eq!(pass(&mut h, id), 60);
    judged(&mut h, "Capture recorded");
    assert!(
        toast(&h)
            .1
            .starts_with("60 frames at 30fps, 8x8. Stored as the baseline"),
        "{:?}",
        toast(&h)
    );
    assert!(
        has(&h, "driven at LUCID's own times"),
        "the note above the page"
    );
    capture(&mut h, id);
    assert!(pass(&mut h, id) < 60, "the platform is measured first");
    assert_eq!(pass(&mut h, id), 60);
    judged(&mut h, "Capture matches its baseline");
}

#[test]
fn capture_frames_needs_a_page_that_answers() {
    let mut h = dev("lucid-dark", WIDE);
    click(&mut h, "More preview actions");
    h.get_by_label_contains("Capture frames").click();
    h.run_steps(3);
    assert_eq!(toast(&h).1, "Open a local page in this agent first.");
    let mut h = dev("lucid-dark", WIDE);
    served(&mut h);
    click(&mut h, "More preview actions");
    h.get_by_label_contains("Capture frames").click();
    // Six pings of 1.2 s with pauses; the harness steps a quarter second.
    h.run_steps(60);
    assert!(
        toast(&h)
            .1
            .starts_with("This preview is not answering yet."),
        "{:?}",
        toast(&h)
    );
}

/// Nothing overlaps with the card open, at the smallest window's panel and the default one.
#[test]
fn the_card_and_the_note_fit_in_both_themes() {
    for theme in ["lucid-dark", "lucid-light"] {
        for size in [WIDE, vec2(520.0, 600.0)] {
            let mut h = dev(theme, size);
            let id = armed(&mut h);
            choose(&mut h, id);
            h.run_steps(5);
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{theme} {size:?}: {report:?}");
            for label in [
                "Plugins",
                "Reload",
                "Device",
                "Mute the preview",
                "Browser",
                "Pick",
                "Screenshot to chat",
                "More preview actions",
                "Cancel",
                "Attach to chat",
            ] {
                let at = h.get_by_label(label).rect();
                assert!(
                    at.left() >= 0.0 && at.right() <= size.x,
                    "{theme} {size:?} {label}: {at:?}"
                );
            }
        }
    }
}

/// The questions put to the page since the last look.
fn asked(h: &Panel) -> Vec<Value> {
    calls(&commands(h), "post")
        .into_iter()
        .filter(|m| m["__lucid"] == "inspect")
        .map(|m| m["cmd"].clone())
        .collect()
}

#[test]
fn the_arrow_keys_still_drive_the_page_after_a_card() {
    let mut h = dev("lucid-dark", WIDE);
    let id = armed(&mut h);
    choose(&mut h, id);
    h.key_press(Key::Escape);
    h.run_steps(4);
    commands(&h);
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(
        asked(&h),
        [
            json!({"pick": "move", "dir": "next"}),
            json!({"pick": "choose"})
        ],
        "with the focus on Pick"
    );
    assert!(has(&h, "Esc stops."), "Enter did not press the Pick button");
}

#[test]
fn reload_keeps_picking_and_a_page_that_never_answers_stops_it() {
    let mut h = dev("lucid-dark", WIDE);
    let id = armed(&mut h);
    click(&mut h, "Reload");
    h.run_steps(5);
    page(&mut h, id, Event::Loaded);
    assert!(asked(&h).contains(&json!({"pick": "start"})), "armed again");
    assert!(has(&h, "Esc stops."));
    h.run_steps(10);
    assert!(!has(&h, "Esc stops."), "no answer in time");
}

#[test]
fn a_frame_too_large_for_the_view_is_said() {
    let mut h = dev("lucid-dark", WIDE);
    let id = served(&mut h);
    capture(&mut h, id);
    says(&mut h, id, &json!({"__lucid": "host-too-large"}));
    assert!(toast(&h).1.contains("too large"), "{:?}", toast(&h));
}

/// On X11 the page keeps the keyboard after a click into it until the window asks for it back.
#[test]
fn a_press_outside_the_page_takes_the_keyboard_back() {
    let mut h = dev("lucid-dark", WIDE);
    let id = served(&mut h);
    click(&mut h, "Mute the preview");
    assert!(commands(&h).contains(&Command::Blur(id)));
}

/// The question before the agent's server, at every size and in both themes: nothing overlaps, and
/// the pointer reaches the button. `LUCID_UX_OUT=<folder>` also saves pictures.
#[test]
fn the_question_fits_and_the_pointer_reaches_open() {
    for theme in ["lucid-dark", "lucid-light"] {
        for size in [
            vec2(520.0, 600.0),
            vec2(940.0, 600.0),
            vec2(1320.0, 860.0),
            vec2(1920.0, 1080.0),
            vec2(2560.0, 1440.0),
        ] {
            let mut h = dev(theme, size);
            agent(&mut h, "http://localhost:5173");
            h.run_steps(5);
            click(&mut h, "Agent");
            h.run_steps(3);
            let at = format!("{theme}-{}x{}", size.x, size.y);
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{at}: {report:?}");
            let save = |h: &mut Panel, name: &str| {
                if let Ok(folder) = std::env::var("LUCID_UX_OUT") {
                    let picture = h.render().expect("a picture");
                    picture
                        .save(format!("{folder}/{name}-{at}.png"))
                        .expect("saved");
                }
            };
            save(&mut h, "ask");
            let button = h.get_by_label("Open http://localhost:5173").rect();
            assert!(
                button.right() <= size.x && button.bottom() <= size.y,
                "{at}: {button:?}"
            );
            click(&mut h, "Open http://localhost:5173");
            h.run_steps(5);
            assert_eq!(remote(&h).len(), 1, "{at}");
            assert!(audit_harness(&h).is_clean(), "{at}: the note");
            save(&mut h, "network-note");
        }
    }
}

/// A page hidden by a tab switch gives the keyboard back too.
#[test]
fn a_press_takes_the_keyboard_back_from_hidden_pages_too() {
    let mut h = dev("lucid-dark", WIDE);
    let yours = served(&mut h);
    agent(&mut h, "/tmp/wide.html");
    h.run_steps(5);
    click(&mut h, "Agent");
    commands(&h);
    click(&mut h, "Mute the preview");
    let sent = commands(&h);
    assert!(sent.contains(&Command::Blur(yours)), "{sent:?}");
}

#[test]
fn a_refused_address_is_said_in_one_line() {
    let mut h = dev("lucid-dark", WIDE);
    open(&mut h, "http://localhost:5173");
    h.run_steps(5);
    let id = loads(&commands(&h))[0].0;
    says(&mut h, id, &json!({"__lucid": "host-refused"}));
    assert!(has(&h, "tried to open another address"));
    click(&mut h, "Reload");
    h.run_steps(5);
    assert!(!has(&h, "tried to open another address"), "a new load");
}
