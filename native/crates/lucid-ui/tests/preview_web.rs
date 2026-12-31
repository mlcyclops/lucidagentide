// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Preview's web pages, driven through the UI. The test plays the host of the web views: it takes
//! what the panel asks for and answers as a page would.

mod preview_fake;

use std::sync::atomic::Ordering;

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::preview::Screenshot;
use lucid_ui::areas::{Area, AreaCtx, ShellEvent};
use lucid_webview::message;
use lucid_webview::views::{Command, Event, Source, ViewId, Views};
use preview_fake::{State, WIDE, agent, click, has, open, with_web};
use serde_json::{Value, json};

type Panel = Harness<'static, State>;

fn web() -> Panel {
    with_web("lucid-dark", WIDE)
}

fn views(h: &Panel) -> Views {
    h.state().views.clone().expect("web views")
}

fn commands(h: &Panel) -> Vec<Command> {
    views(h).take_commands()
}

/// The page that was loaded last.
fn loaded(commands: &[Command]) -> (ViewId, &Source) {
    commands
        .iter()
        .rev()
        .find_map(|c| match c {
            Command::Load(id, source) => Some((*id, source)),
            _ => None,
        })
        .expect("a page was loaded")
}

fn calls<'a>(commands: &'a [Command], key: &str) -> Vec<&'a Value> {
    let calls = commands.iter().filter_map(|c| match c {
        Command::Call(_, call) => call.get(key),
        _ => None,
    });
    calls.collect()
}

fn page(h: &mut Panel, id: ViewId, event: Event) {
    views(h).push(id, event);
    h.run_steps(3);
}

fn says(h: &mut Panel, id: ViewId, body: &Value) {
    let message = message::parse(&body.to_string()).expect("a message");
    page(h, id, Event::Message(message));
}

/// Opens `path` and returns its view.
fn opened(h: &mut Panel, path: &str) -> ViewId {
    open(h, path);
    let commands = commands(h);
    let (id, _) = loaded(&commands);
    id
}

#[test]
fn a_page_loads_into_a_web_view_and_nothing_starts_before_it() {
    let mut h = web();
    h.run_steps(5);
    assert_eq!(commands(&h), []);
    open(&mut h, "/tmp/mine.md");
    assert_eq!(commands(&h), [], "markdown needs none");

    open(&mut h, "/tmp/page.html");
    let sent = commands(&h);
    let (id, source) = loaded(&sent);
    let Source::Document {
        mime,
        body,
        sandbox,
    } = source
    else {
        panic!("not a document: {source:?}");
    };
    assert_eq!(*mime, "text/html; charset=utf-8");
    assert_eq!(body, b"<h1>page.html</h1>");
    assert_eq!(*sandbox, Some("allow-scripts allow-forms allow-modals"));
    assert_eq!(
        h.get_by_role(Role::WebView).accesskit_node().label(),
        Some("page.html".into())
    );

    // The next file closes the page it replaces.
    open(&mut h, "/tmp/mine.md");
    assert!(commands(&h).contains(&Command::Close(id)));
}

#[test]
fn a_page_that_cannot_be_read_says_why_and_starts_no_web_view() {
    let mut h = web();
    open(&mut h, "/tmp/gone.html");
    assert!(has(&h, "file not found or unreadable"));
    open(&mut h, "/tmp/empty.html");
    assert!(has(&h, "the file is empty"));
    assert_eq!(commands(&h), []);

    // An engine that never answers leaves it loading, not shown.
    h.state_mut().engine.silent = "/api/preview/probe";
    open(&mut h, "/tmp/page.html");
    assert!(has(&h, "Loading page.html"));
    assert_eq!(commands(&h), []);
}

#[test]
fn a_web_view_that_cannot_start_says_so() {
    let mut h = web();
    let id = opened(&mut h, "/tmp/page.html");
    page(&mut h, id, Event::Failed("no display".into()));
    assert!(has(&h, "Can't show this page - no display."));
    assert!(h.query_by_role(Role::WebView).is_none());
}

#[test]
fn a_pdf_is_shown_by_the_viewer_of_the_web_view() {
    let mut h = web();
    open(&mut h, "/tmp/report.pdf");
    let sent = commands(&h);
    let (_, source) = loaded(&sent);
    let Source::Document {
        mime,
        body,
        sandbox,
    } = source
    else {
        panic!("not a document: {source:?}");
    };
    assert_eq!((*mime, *sandbox), ("application/pdf", None));
    assert_eq!(body, b"%PDF-1.4");
}

#[test]
fn only_an_approved_https_site_loads() {
    let mut h = web();
    open(&mut h, "https://example.com%2Funknown");
    assert!(has(&h, "Remote site not approved for preview"));
    open(&mut h, "http://example.com%2Fapproved");
    assert!(has(&h, "Remote site not approved for preview"));
    assert_eq!(commands(&h), []);

    open(&mut h, "https://example.com/approved");
    let sent = commands(&h);
    let (_, source) = loaded(&sent);
    assert!(
        matches!(source, Source::Remote { url, .. } if url == "https://example.com/approved"),
        "{source:?}"
    );

    h.state_mut().engine.silent = "/api/preview/egress-check";
    open(&mut h, "https://example.com/approved");
    assert!(has(
        &h,
        "Checking whether https://example.com/approved is approved"
    ));
}

#[test]
fn the_agents_page_waits_for_its_tab_and_reload_reads_it_again() {
    let mut h = web();
    agent(&mut h, "/tmp/page.html");
    assert!(has(&h, "new update"));
    assert_eq!(commands(&h), [], "nobody has looked yet");
    click(&mut h, "Agent");
    let first = commands(&h);
    let (id, _) = loaded(&first);
    click(&mut h, "Reload");
    let again = commands(&h);
    assert_eq!(loaded(&again).0, id, "the same web view");
}

#[test]
fn closing_the_panel_closes_the_page_and_opening_it_loads_it_again() {
    let mut h = web();
    let id = opened(&mut h, "/tmp/page.html");
    assert!(views(&h).take_shown());
    h.state_mut().drawn = false;
    h.run_steps(1);
    assert!(!views(&h).take_shown(), "the host closes every view now");
    page(&mut h, id, Event::Closed);

    h.state_mut().drawn = true;
    h.run_steps(4);
    let sent = commands(&h);
    assert_ne!(loaded(&sent).0, id);
    assert!(h.query_by_role(Role::WebView).is_some());
}

#[test]
fn a_wide_page_fits_and_a_picked_zoom_turns_fit_off() {
    let mut h = web();
    let id = opened(&mut h, "/tmp/wide.html");
    let size = json!({"__lucid": "preview-size", "w": 2608, "h": 900, "vw": 1304, "vh": 780, "fixed": false});
    says(&mut h, id, &size);
    assert!(has(&h, "50%"));
    let sent = commands(&h);
    let layout = calls(&sent, "layout")[0];
    assert_eq!(layout["w"], 2608.0);
    assert_eq!(layout["zoom"], 0.5);

    click(&mut h, "+");
    assert!(has(&h, "60%"));
    // Ctrl+wheel inside the page arrives as a message.
    let wheel = json!({"__lucid": "preview-zoom-wheel", "deltaY": -100, "deltaMode": 0});
    says(&mut h, id, &wheel);
    assert!(has(&h, "70%"));
    click(&mut h, "Fit");
    assert!(has(&h, "50%"));
}

#[test]
fn a_phone_lays_the_page_out_at_its_size() {
    let mut h = web();
    opened(&mut h, "/tmp/page.html");
    click(&mut h, "Device");
    h.get_by_label_contains("Phone (Portrait)").click();
    h.run_steps(4);
    let sent = commands(&h);
    let layout = calls(&sent, "layout")[0];
    assert_eq!((&layout["w"], &layout["h"]), (&json!(390.0), &json!(844.0)));
    assert_eq!(layout["device"], true);
    assert!(layout["zoom"].as_f64().expect("zoom") < 1.0);
}

#[test]
fn pan_and_wheel_zoom_reach_the_page() {
    let mut h = web();
    let id = opened(&mut h, "/tmp/page.html");
    click(&mut h, "Pan");
    assert_eq!(calls(&commands(&h), "pan"), [&json!(true)]);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    assert_eq!(calls(&commands(&h), "scroll"), [&json!([0.0, 40.0])]);
    // Escape typed in the page.
    says(&mut h, id, &json!({"__lucid": "host-escape"}));
    assert!(h.query_by_label("Pan").is_some());
    assert_eq!(calls(&commands(&h), "pan"), [&json!(false)]);

    click(&mut h, "More preview actions");
    h.get_by_label("Wheel zoom off").click();
    h.run_steps(3);
    let mode = json!({"__lucid": "preview-zoom-mode", "enabled": true});
    assert_eq!(calls(&commands(&h), "post"), [&mode]);
}

#[test]
fn a_link_in_the_page_opens_only_after_the_user_agrees() {
    let mut h = web();
    let id = opened(&mut h, "/tmp/page.html");
    let link = |url: &str| json!({"__lucid": "preview-external-link", "url": url});
    says(&mut h, id, &link("javascript:alert(1)"));
    assert_eq!(h.state().toasts.len(), 0);
    says(&mut h, id, &link("https://example.com/a"));
    assert!(has(&h, "Open this preview link in your browser?"));
    assert_eq!(h.state().requests.take_external(), [""; 0]);
    click(&mut h, "Open in browser");
    assert_eq!(
        h.state().requests.take_external(),
        ["https://example.com/a"]
    );
}

#[test]
fn a_link_to_a_file_beside_the_page_says_that_it_was_not_followed() {
    let mut h = web();
    let id = opened(&mut h, "/tmp/page.html");
    says(
        &mut h,
        id,
        &json!({"__lucid": "preview-local-link", "href": "two.html"}),
    );
    assert!(has(&h, "Preview didn't follow this link"));
    assert!(has(&h, "two.html"));
    assert_eq!(h.state().requests.take_external(), [""; 0]);
}

#[test]
fn a_narrow_panel_has_the_zoom_steps_in_the_more_menu() {
    let mut h = with_web("lucid-dark", preview_fake::NARROW);
    opened(&mut h, "/tmp/page.html");
    assert!(h.query_by_label("Zoom in").is_none());
    click(&mut h, "More preview actions");
    h.get_by_label("Zoom in 100%").click();
    h.run_steps(3);
    click(&mut h, "More preview actions");
    assert!(h.query_by_label_contains("Zoom in 1").is_some());
    assert!(
        h.query_by_label_contains("Zoom in 100%").is_none(),
        "zoomed"
    );

    let mut wide = web();
    opened(&mut wide, "/tmp/page.html");
    click(&mut wide, "More preview actions");
    assert!(wide.query_by_label_contains("Zoom in 1").is_none());
}

#[test]
fn a_page_that_dies_says_what_happened() {
    let mut h = web();
    let id = opened(&mut h, "/tmp/page.html");
    let fine =
        json!({"__lucid": "preview-health", "emptyBody": false, "errors": ["error: a warning"]});
    says(&mut h, id, &fine);
    assert!(!has(&h, "The page rendered nothing"));
    let dead =
        json!({"__lucid": "preview-health", "emptyBody": true, "errors": ["error: x is null"]});
    says(&mut h, id, &dead);
    assert!(has(&h, "The page rendered nothing"));
    assert!(has(&h, "x is null"));
    click(&mut h, "Dismiss");
    assert!(!has(&h, "The page rendered nothing"));
}

#[test]
fn the_window_of_an_electron_app_offers_to_run_it_and_a_refusal_is_said() {
    let mut h = web();
    let id = opened(&mut h, "/tmp/window.html");
    let dead = json!({"__lucid": "preview-health", "emptyBody": true, "errors": ["error: require is not defined"]});
    says(&mut h, id, &dead);
    assert!(has(&h, "This looks like an Electron app"));
    click(&mut h, "Run with Electron");
    let toast = h.state().toasts.last().expect("a toast");
    assert_eq!(
        (toast.title.as_str(), toast.desc.as_str()),
        ("Couldn't launch", "no display")
    );
}

/// The events the panel raised, given to an area that keeps screenshots.
fn screenshots(h: &Panel) -> Vec<String> {
    #[derive(Debug, Default)]
    struct Chat(Vec<String>);
    impl Area for Chat {
        fn id(&self) -> lucid_ui::areas::AreaId {
            lucid_ui::areas::AreaId::Chat
        }
        fn ui(&mut self, _: &mut egui::Ui, _: &AreaCtx<'_>) {}
        fn on_event(&mut self, event: &ShellEvent, _: &AreaCtx<'_>) {
            if let Some(Screenshot(url)) = event.get() {
                self.0.push(url.clone());
            }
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

/// The title of the newest toast.
fn toast(h: &Panel) -> String {
    h.state().toasts.last().expect("a toast").title.clone()
}

fn png() -> Vec<u8> {
    let picture = image::RgbImage::from_pixel(1320, 780, image::Rgb([200, 30, 30]));
    let mut out = std::io::Cursor::new(Vec::new());
    picture
        .write_to(&mut out, image::ImageFormat::Png)
        .expect("png");
    out.into_inner()
}

#[test]
fn a_screenshot_of_the_page_goes_to_the_chat_and_a_failed_one_is_said() {
    // One panel each: a toast lies over its buttons for a while.
    let mut h = web();
    click(&mut h, "Screenshot to chat");
    assert_eq!(toast(&h), "Nothing to capture");

    let mut h = web();
    let id = opened(&mut h, "/tmp/page.html");
    click(&mut h, "Screenshot to chat");
    assert_eq!(commands(&h).last(), Some(&Command::Shot(id)));
    page(&mut h, id, Event::Shot(Ok(png())));
    let got = screenshots(&h);
    assert_eq!(got.len(), 1);
    assert!(got[0].starts_with("data:image/png;base64,"));
    assert_eq!(toast(&h), "Screenshot added to chat");

    let mut h = web();
    let id = opened(&mut h, "/tmp/page.html");
    click(&mut h, "Screenshot to chat");
    page(&mut h, id, Event::Shot(Err("no picture".into())));
    assert_eq!(toast(&h), "Capture failed");
    assert_eq!(screenshots(&h).len(), 0);
}

#[test]
fn a_screenshot_of_markdown_is_what_was_drawn() {
    let mut h = web();
    open(&mut h, "/tmp/mine.md");
    click(&mut h, "Screenshot to chat");
    h.run_steps(3);
    let got = screenshots(&h);
    let data = got[0]
        .strip_prefix("data:image/png;base64,")
        .expect("a PNG");
    let bytes =
        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data).expect("base64");
    let picture = image::load_from_memory(&bytes).expect("png").to_rgb8();
    assert_eq!(picture.width(), 1304);
    // The dark page, not the panel's head.
    assert_eq!(picture.get_pixel(3, 3).0, [0x0b, 0x0b, 0x10]);
}

#[test]
fn drawing_on_a_page_uses_its_photograph_until_the_layer_is_cleared() {
    let mut h = web();
    let id = opened(&mut h, "/tmp/page.html");
    let pick = |h: &mut Panel, row: &str| {
        click(h, "More preview actions");
        click(h, "Markup tools");
        h.get_by_label(row).click();
        h.run_steps(3);
    };
    pick(&mut h, "Rectangle");
    assert!(commands(&h).contains(&Command::Shot(id)));
    page(&mut h, id, Event::Shot(Ok(png())));
    assert!(h.query_by_role(Role::WebView).is_none(), "the still shows");
    assert!(h.query_by_label("Markup layer").is_some());
    pick(&mut h, "Cursor");
    assert!(
        h.query_by_role(Role::WebView).is_some(),
        "nothing was drawn"
    );

    pick(&mut h, "Pen");
    page(&mut h, id, Event::Shot(Err("no picture".into())));
    assert_eq!(
        h.state().toasts.last().expect("toast").title,
        "Can't draw on this page"
    );
    assert!(h.query_by_role(Role::WebView).is_some());
}

#[test]
fn the_agents_tools_reach_its_page_and_every_answer_names_the_viewport() {
    let mut h = web();
    agent(&mut h, "/tmp/page.html");
    click(&mut h, "Agent");
    let sent = commands(&h);
    let (id, _) = loaded(&sent);
    page(&mut h, id, Event::Loaded);
    commands(&h);
    let ask = json!({"id": "i1", "command": {"selector": "h1"}});
    h.state()
        .engine
        .commands
        .lock()
        .expect("commands")
        .push_back(ask);
    // Asked again every 0.45 s; a step is a quarter second.
    h.run_steps(6);
    let sent = commands(&h);
    let inspect = json!({"__lucid": "inspect", "id": "i1", "cmd": {"selector": "h1"}});
    assert_eq!(calls(&sent, "post"), [&inspect]);
    let posted = |h: &Panel| {
        let mut posts = h.state().engine.posts.lock().expect("posts");
        std::mem::take(&mut *posts)
    };
    let answer = |id: &str| json!({"__lucid": "inspect-result", "id": id, "result": {"count": 1}});
    says(&mut h, id, &answer("other"));
    assert_eq!(posted(&h), []);
    says(&mut h, id, &answer("i1"));
    let got = posted(&h);
    assert_eq!(got.len(), 1);
    let (path, body) = &got[0];
    assert_eq!(path, "/api/preview/inspect/result");
    assert_eq!(
        (&body["id"], &body["result"]["count"]),
        (&json!("i1"), &json!(1))
    );
    assert_eq!(body["result"]["viewport"]["device"], "desktop");

    // A page that never answers: the tool is told after three seconds.
    let ask = json!({"id": "i2", "command": {"action": "click", "selector": "#go"}});
    h.state()
        .engine
        .commands
        .lock()
        .expect("commands")
        .push_back(ask);
    h.run_steps(24);
    let got = posted(&h);
    assert_eq!(got.len(), 1);
    let error = got[0].1["result"]["error"].as_str().expect("an error");
    assert!(error.contains("didn't respond"), "{error}");
}

#[test]
fn a_closed_panel_and_an_empty_agent_tab_ask_the_engine_nothing() {
    let mut h = web();
    open(&mut h, "/tmp/page.html");
    let relayed = |h: &Panel| {
        let calls = h.state().engine.calls.lock().expect("calls");
        calls.iter().filter(|c| c.contains("inspect/next")).count()
    };
    h.run_steps(10);
    assert_eq!(relayed(&h), 0);
    agent(&mut h, "/tmp/page.html");
    h.run_steps(10);
    let while_open = relayed(&h);
    assert!(while_open > 0);
    h.state_mut().drawn = false;
    h.run_steps(20);
    assert_eq!(relayed(&h), while_open);
}

#[test]
fn a_file_can_be_shown_in_its_folder_and_opened_outside() {
    let mut h = web();
    assert!(h.query_by_label("Show in folder").is_none());
    assert!(h.get_by_label("Browser").accesskit_node().is_disabled());
    open(&mut h, "file:///tmp/my%20page/page.html");
    click(&mut h, "Show in folder");
    click(&mut h, "Browser");
    // On Windows this address names no drive, so it stays as it was given.
    let file = if cfg!(windows) {
        "file:///tmp/my%20page/page.html"
    } else {
        "/tmp/my page/page.html"
    };
    let log = h.state().outside.lock().expect("log").clone();
    assert_eq!(log, [format!("folder {file}"), format!("open {file}")]);
    assert_eq!(toast(&h), "Opened in your browser");

    let refused = |press: &str| {
        let mut h = web();
        open(&mut h, "/tmp/page.html");
        h.state().outside_works.store(false, Ordering::SeqCst);
        click(&mut h, press);
        toast(&h)
    };
    assert_eq!(refused("Browser"), "Could not open it");
    assert_eq!(refused("Show in folder"), "Couldn't open the folder");
}

#[test]
fn the_agents_command_waits_for_its_page_to_load_and_gives_up_on_one_that_never_does() {
    let mut h = web();
    agent(&mut h, "/tmp/page.html");
    assert_eq!(commands(&h), [], "nobody has looked yet");
    let ask = |h: &Panel, id: &str| {
        let ask = json!({"id": id, "command": {"selector": "h1"}});
        h.state()
            .engine
            .commands
            .lock()
            .expect("commands")
            .push_back(ask);
    };
    let posted = |h: &Panel| std::mem::take(&mut *h.state().engine.posts.lock().expect("posts"));
    let inspect = |id: &str| json!({"__lucid": "inspect", "id": id, "cmd": {"selector": "h1"}});
    ask(&h, "i1");
    h.run_steps(6);
    let sent = commands(&h);
    let (view, _) = loaded(&sent);
    assert_eq!(
        calls(&sent, "post"),
        Vec::<&Value>::new(),
        "nothing before the page loaded"
    );
    assert_eq!(posted(&h), [], "not refused while the page loads");
    page(&mut h, view, Event::Loaded);
    h.run_steps(2);
    assert!(calls(&commands(&h), "post").contains(&&inspect("i1")));
    says(
        &mut h,
        view,
        &json!({"__lucid": "inspect-result", "id": "i1", "result": {}}),
    );
    assert_eq!(posted(&h).len(), 1);

    // A reload starts the wait again; a page that never loads is given up on in time.
    click(&mut h, "Agent");
    click(&mut h, "Reload");
    commands(&h);
    ask(&h, "i2");
    h.run_steps(8);
    assert!(!calls(&commands(&h), "post").contains(&&inspect("i2")));
    assert_eq!(posted(&h), []);
    // Well inside the 8 s after which the engine gives up on the call.
    h.run_steps(16);
    let got = posted(&h);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].1["id"], "i2");
    assert!(got[0].1["result"]["error"].is_string());
}

#[test]
fn a_command_that_waits_for_one_page_is_not_handed_to_the_next() {
    let mut h = web();
    agent(&mut h, "/tmp/page.html");
    let ask = json!({"id": "i1", "command": {"action": "click", "selector": "button"}});
    h.state()
        .engine
        .commands
        .lock()
        .expect("commands")
        .push_back(ask);
    h.run_steps(6);
    let first = commands(&h);
    loaded(&first);
    assert_eq!(
        calls(&first, "post"),
        Vec::<&Value>::new(),
        "held while the first page loads"
    );
    // The agent opens another page before the first has loaded.
    agent(&mut h, "/tmp/wide.html");
    let mut sent = Vec::new();
    for _ in 0..10 {
        h.run_steps(1);
        let more = commands(&h);
        // Whatever is loaded from here on is the other page.
        let views: Vec<ViewId> = more
            .iter()
            .filter_map(|c| match c {
                Command::Load(id, _) => Some(*id),
                _ => None,
            })
            .collect();
        sent.extend(more);
        for view in views {
            page(&mut h, view, Event::Loaded);
        }
    }
    assert!(
        !calls(&sent, "post").iter().any(|p| p["id"] == "i1"),
        "the other page got the first page's command"
    );
    let posts = std::mem::take(&mut *h.state().engine.posts.lock().expect("posts"));
    assert_eq!(posts.len(), 1, "the tool is told");
    assert_eq!(posts[0].1["id"], "i1");
    assert!(posts[0].1["result"]["error"].is_string());
}

#[test]
fn pan_turned_off_after_a_reload_reaches_the_page() {
    let mut h = web();
    let id = opened(&mut h, "/tmp/page.html");
    click(&mut h, "Pan");
    commands(&h);
    // A reload turns Pan off; the web view is the same one and must drop its layer for moving.
    click(&mut h, "Reload");
    page(&mut h, id, Event::Loaded);
    assert_eq!(calls(&commands(&h), "pan"), [&json!(false)]);
}
