// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Pick element, mute and capture frames in the whole window, at every window size and in both
//! themes, driven by the pointer and the keys. `LUCID_UX_OUT=<folder>` also saves pictures.

mod preview_fake;

use std::sync::Arc;

use egui::accesskit::Role;
use egui::{Event as Input, Key, Modifiers, PointerButton, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::preview::{Desktop, PathCall};
use lucid_ui::areas::{Engine, EngineCall, EngineReply, EngineStream, StreamCall};
use lucid_ui::shell::Shell;
use lucid_ui_kit::audit::audit_harness;
use lucid_webview::message;
use lucid_webview::views::{Command, Event, Views};
use preview_fake::Fake;
use serde_json::{Value, json};

const SIZES: [Vec2; 4] = [
    vec2(940.0, 600.0),
    vec2(1320.0, 860.0),
    vec2(1920.0, 1080.0),
    vec2(2560.0, 1440.0),
];
const HINT: &str = "Click an element to pick it";

#[derive(Debug, Clone)]
struct Quiet(Fake);

impl Engine for Quiet {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if call.path == "/api/attachments/policy" {
            let data = json!({"ok": true, "data": {"enabled": true, "files": 8, "bytes": 1_000_000, "retentionDays": 7}});
            return reply(Ok(data.to_string()));
        }
        if call.path == "/api/attachments" {
            let body: Value = serde_json::from_str(call.body.as_deref().unwrap_or_default())
                .expect("a staged file");
            let data = json!({"ok": true, "data": {"ok": true, "attachment": {
                "id": "s1", "name": body["name"], "ext": "md", "kind": "text", "label": "Markdown",
                "bytes": 100, "stagedPath": "/staged/s1", "chars": 100, "truncated": false}}});
            return reply(Ok(data.to_string()));
        }
        self.0.call(call, reply);
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, _: StreamCall) -> EngineStream {
        EngineStream::new().0
    }
}

type Window = Harness<'static, (Shell, Views)>;

fn window(theme: &str, size: Vec2) -> Window {
    let mut shell = Shell::new(Box::new(Quiet(Fake::default())));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, (shell, views): &mut (Shell, Views)| {
                let nothing: PathCall = Arc::new(|_| true);
                Desktop {
                    views: Some(views.clone()),
                    show_in_folder: Arc::clone(&nothing),
                    open_file: nothing,
                }
                .install(ui.ctx());
                shell.ui(ui);
            },
            (shell, Views::default()),
        );
    h.run_steps(4);
    h
}

/// Presses and releases the pointer at the middle of the button `name`: it has to be on top there.
fn click(h: &mut Window, name: &str) {
    let at = h.get_by_role_and_label(Role::Button, name).rect().center();
    pointer(h, at);
}

fn pointer(h: &mut Window, at: egui::Pos2) {
    h.hover_at(at);
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(Input::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.run_steps(1);
    }
    h.run_steps(4);
}

fn shows(h: &Window, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

fn focused(h: &Window, name: &str) -> bool {
    h.query_all_by_label(name)
        .any(|n| n.accesskit_node().is_focused())
}

fn says(h: &mut Window, id: lucid_webview::views::ViewId, body: &Value) {
    let message = message::parse(&body.to_string()).expect("a message");
    h.state().1.push(id, Event::Message(message));
    h.run_steps(4);
}

fn save(h: &mut Window, name: &str) {
    let Ok(folder) = std::env::var("LUCID_UX_OUT") else {
        return;
    };
    h.run_steps(2);
    let picture = h.render().expect("a picture");
    picture.save(format!("{folder}/{name}.png")).expect("saved");
}

/// Opens a served page on the Preview and arms Pick by its button.
fn armed(h: &mut Window) -> lucid_webview::views::ViewId {
    click(h, "Preview");
    let field = h.get_by_label("Open a local file");
    field.focus();
    field.type_text("/tmp/page.html");
    h.run_steps(2);
    click(h, "Open");
    let id = h
        .state()
        .1
        .take_commands()
        .into_iter()
        .find_map(|c| match c {
            Command::Load(id, _) => Some(id),
            _ => None,
        })
        .expect("the page loads");
    h.state().1.push(id, Event::Loaded);
    h.run_steps(4);
    h.state().1.take_commands();
    click(h, "Pick");
    let asked = h
        .state()
        .1
        .take_commands()
        .into_iter()
        .find_map(|c| match c {
            Command::Call(_, call) if call["post"]["__lucid"] == "inspect" => {
                Some(call["post"]["id"].clone())
            }
            _ => None,
        })
        .expect("the page is asked");
    says(
        h,
        id,
        &json!({"__lucid": "inspect-result", "id": asked, "result": {"ok": true}}),
    );
    id
}

fn choose(h: &mut Window, id: lucid_webview::views::ViewId) {
    says(
        h,
        id,
        &json!({"__lucid": "pick-select",
            "detail": {"selector": "#go", "unique": true, "tag": "button", "label": "button#go"},
            "shown": {"x": 10, "y": 10, "w": 100, "h": 30, "vw": 400}}),
    );
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(800, 600, image::Rgb([60, 90, 200]))
        .write_to(&mut png, image::ImageFormat::Png)
        .expect("png");
    h.state().1.push(id, Event::Shot(Ok(png.into_inner())));
    // The picture is cut on a thread of its own.
    for _ in 0..400 {
        h.run_steps(1);
        if shows(h, "Picked element") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.run_steps(6);
}

#[test]
fn pick_mute_and_capture_work_by_pointer_and_keys_at_every_size() {
    for theme in ["lucid-dark", "lucid-light"] {
        for size in SIZES {
            let at = format!("{theme}-{}x{}", size.x, size.y);
            let mut h = window(theme, size);
            let id = armed(&mut h);
            assert!(shows(&h, HINT), "{at}: armed");
            save(&mut h, &format!("armed-{at}"));

            choose(&mut h, id);
            assert!(
                focused(&h, "Note for the agent (optional)"),
                "{at}: focus goes into the card"
            );
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{at}: {report:?}");
            for name in [
                "Cancel",
                "Attach to chat",
                "Pick",
                "Mute the preview",
                "More preview actions",
            ] {
                let r = h.get_by_role_and_label(Role::Button, name).rect();
                assert!(
                    r.left() >= 0.0 && r.right() <= size.x && r.bottom() <= size.y,
                    "{at} {name}: {r:?}"
                );
            }
            save(&mut h, &format!("card-{at}"));

            // Tab: note, Cancel, Attach.
            h.key_press(Key::Tab);
            h.run_steps(3);
            assert!(focused(&h, "Cancel"), "{at}: Tab to Cancel");
            h.key_press(Key::Tab);
            h.run_steps(3);
            assert!(focused(&h, "Attach to chat"), "{at}: Tab to Attach");
            h.key_press(Key::Tab);
            h.run_steps(3);
            assert!(
                focused(&h, "Note for the agent (optional)"),
                "{at}: Tab stays in the card"
            );
            h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
            h.run_steps(3);
            assert!(focused(&h, "Attach to chat"), "{at}: Shift+Tab goes back");

            // Esc closes the card only, and the focus is back on Pick.
            h.key_press(Key::Escape);
            h.run_steps(4);
            assert!(
                !shows(&h, "Attach to chat") && shows(&h, HINT),
                "{at}: Esc closes the card"
            );
            assert!(focused(&h, "Pick"), "{at}: focus returns");
            h.key_press(Key::Escape);
            h.run_steps(4);
            assert!(!shows(&h, HINT), "{at}: Esc stops");

            click(&mut h, "Mute the preview");
            save(&mut h, &format!("muted-{at}"));

            click(&mut h, "More preview actions");
            assert!(shows(&h, "Capture frames"), "{at}: the menu");
            save(&mut h, &format!("menu-{at}"));
            h.key_press(Key::Escape);
            h.run_steps(4);
            assert!(!shows(&h, "Capture frames"), "{at}: Esc closes the menu");
            assert!(
                focused(&h, "More preview actions"),
                "{at}: focus returns from the menu"
            );
        }
    }
}

/// From the card to the main composer's tray, in the whole window.
#[test]
fn an_attached_element_shows_on_the_main_composer() {
    let mut h = window("lucid-dark", SIZES[1]);
    let id = armed(&mut h);
    choose(&mut h, id);
    click(&mut h, "Attach to chat");
    h.run_steps(10);
    assert!(shows(&h, "#go"), "the chip is labelled with the selector");
    assert!(shows(&h, "picked-element-1.png"), "the picture");
    assert!(!shows(&h, "Blocked"), "the document is staged");
    assert!(focused(&h, "Pick"), "the focus is back");
    save(&mut h, "attached-lucid-dark-1320x860");
}
