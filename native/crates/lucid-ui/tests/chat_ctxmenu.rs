// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The right-click menus of the chat (`desktop/renderer/ctxmenu.ts`), driven with real pointer and
//! key events through the whole window: Cut, Copy, Paste, Select all on the message box and the
//! Timeline filter, and the Copy menu on the conversation. `LUCID_SHOTS=<dir>` also saves pictures.

mod chat_fake;
mod lockdown_off;

use chat_fake::stream_over;
use egui::accesskit::Role;
use egui::text_selection::LabelSelectionState;
use egui::{
    Event, Key, Modifiers, MouseWheelUnit, OutputCommand, PointerButton, Pos2, TouchPhase, Vec2,
    ViewportCommand, vec2,
};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::chat::timeline::TOGGLE_TIP;
use lucid_ui::areas::{Engine, EngineCall, EngineReply, EngineStream, StreamCall};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;
use serde_json::json;

const ANSWER: &str = "Alpha bravo charlie delta echo.\n\n```rust\nlet x = 1;\n```\n\nLast line.";
const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const SIZES: [Vec2; 4] = [
    Vec2::new(MIN_SIZE[0], MIN_SIZE[1]),
    WIDE,
    Vec2::new(1920.0, 1080.0),
    Vec2::new(2560.0, 1440.0),
];
const FIELD_MENU: [&str; 4] = [
    "Cut Ctrl+X",
    "Copy Ctrl+C",
    "Paste Ctrl+V",
    "Select all Ctrl+A",
];

/// Answers every prompt with [`ANSWER`] and lists one command.
#[derive(Clone, Debug)]
struct Fake;

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        match call.path.split('?').next().unwrap_or_default() {
            "/api/chat" => reply(Ok(format!(
                "{}\n",
                json!({ "type": "done", "text": ANSWER })
            ))),
            "/api/attachments/policy" => reply(Ok(json!({ "ok": true, "data": {
                "enabled": true, "files": 10, "bytes": 26_214_400, "retentionDays": 7,
            } })
            .to_string())),
            "/api/commands" => reply(Ok(json!({ "ok": true, "data": [
                { "name": "compact", "description": "Shrink" },
            ] })
            .to_string())),
            _ => {}
        }
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        stream_over(self, call)
    }
}

type Window = Harness<'static, Shell>;

fn window(theme: &str, size: Vec2) -> Window {
    let mut shell = Shell::new(Box::new(Fake));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(1.0 / 30.0)
        .with_max_steps(200)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    h
}

/// The window with one prompt and its answer.
fn answered(theme: &str, size: Vec2) -> Window {
    let mut h = window(theme, size);
    write(&mut h, "question");
    h.key_press(Key::Enter);
    h.run();
    h
}

fn write(h: &mut Window, text: &str) {
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    h.get_by_role(Role::MultilineTextInput).type_text(text);
    h.run();
}

fn field(h: &Window) -> String {
    h.get_by_role(Role::MultilineTextInput)
        .value()
        .unwrap_or_default()
}

fn field_focused(h: &Window) -> bool {
    h.get_by_role(Role::MultilineTextInput)
        .accesskit_node()
        .is_focused()
}

/// Every command the next frames send out: copies, and the requests to the window.
#[derive(Default)]
struct Sent {
    copied: Vec<String>,
    paste: bool,
}

fn frames(h: &mut Window) -> Sent {
    let mut sent = Sent::default();
    for _ in 0..8 {
        h.step();
        let out = h.output();
        for c in &out.platform_output.commands {
            if let OutputCommand::CopyText(t) = c {
                sent.copied.push(t.clone());
            }
        }
        sent.paste |= out
            .viewport_output
            .values()
            .any(|v| v.commands.contains(&ViewportCommand::RequestPaste));
    }
    sent
}

/// The press and the release of `button` at `pos`.
fn mouse(button: PointerButton, pos: Pos2) -> [Event; 2] {
    [true, false].map(|pressed| Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    })
}

/// A right click at `pos`, press and release in their own frames as a hand makes them.
fn right_click(h: &mut Window, pos: Pos2) {
    h.hover_at(pos);
    h.step();
    for event in mouse(PointerButton::Secondary, pos) {
        h.event(event);
        h.step();
    }
    h.run();
}

fn drag(h: &mut Window, from: Pos2, to: Pos2) {
    h.hover_at(from);
    h.step();
    h.drag_at(from);
    h.step();
    h.hover_at(from + (to - from) / 2.0);
    h.step();
    h.hover_at(to);
    h.step();
    h.drop_at(to);
    h.run();
}

/// Presses the menu row `label` at its center.
fn pick(h: &mut Window, label: &str) -> Sent {
    h.get_by_label(label).click();
    frames(h)
}

fn has(h: &Window, label: &str) -> bool {
    h.query_by_label(label).is_some()
}

fn enabled(h: &Window, label: &str) -> bool {
    !h.get_by_label(label).accesskit_node().is_disabled()
}

/// Inside the message box, over the first word of "hello world".
fn on_hello(h: &Window) -> Pos2 {
    h.get_by_role(Role::MultilineTextInput).rect().left_center() + vec2(14.0, 0.0)
}

fn select_hello(h: &mut Window) {
    h.key_press(Key::Home);
    for _ in 0..5 {
        h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowRight);
    }
    h.run();
}

fn clean(h: &Window, name: &str) {
    let report = audit_harness(h);
    assert!(report.is_clean(), "{name}: {report:?}");
}

fn shot(h: &mut Window, name: &str) {
    if let Ok(folder) = std::env::var("LUCID_SHOTS") {
        h.render()
            .expect("render")
            .save(format!("{folder}/{name}.png"))
            .expect("save");
    }
}

/// SHELL-231 to SHELL-235.
#[test]
fn message_box_menu_cuts_copies_selects_all_and_pastes() {
    let mut h = window("lucid-dark", WIDE);
    write(&mut h, "hello world");

    // Nothing selected: Cut and Copy are there but off.
    let at = on_hello(&h);
    right_click(&mut h, at);
    assert_eq!(
        FIELD_MENU.map(|l| enabled(&h, l)),
        [false, false, true, true]
    );
    h.key_press(Key::Escape);
    h.run();
    assert!(!has(&h, "Paste Ctrl+V"), "Esc closes the menu");
    assert!(field_focused(&h), "and the field keeps the keyboard");
    assert_eq!(field(&h), "hello world");

    // The selection survives the right click.
    select_hello(&mut h);
    right_click(&mut h, at);
    assert_eq!(FIELD_MENU.map(|l| enabled(&h, l)), [true; 4]);
    assert_eq!(pick(&mut h, "Copy Ctrl+C").copied, ["hello"]);
    assert!(!has(&h, "Copy Ctrl+C"), "a pick closes the menu");
    assert!(field_focused(&h));
    assert_eq!(field(&h), "hello world");

    select_hello(&mut h);
    right_click(&mut h, at);
    assert_eq!(pick(&mut h, "Cut Ctrl+X").copied, ["hello"]);
    assert_eq!(field(&h), " world");
    assert!(field_focused(&h));

    right_click(&mut h, at);
    pick(&mut h, "Select all Ctrl+A");
    h.get_by_role(Role::MultilineTextInput).type_text("new");
    h.run();
    assert_eq!(field(&h), "new", "typing replaces what Select all took");

    // Paste asks the window for the clipboard; its answer lands at the caret, which a right
    // click past the text puts at its end.
    let end = h
        .get_by_role(Role::MultilineTextInput)
        .rect()
        .right_center()
        - vec2(4.0, 0.0);
    right_click(&mut h, end);
    assert!(pick(&mut h, "Paste Ctrl+V").paste);
    h.event(Event::Paste(" text".to_owned()));
    h.run();
    assert_eq!(field(&h), "new text");

    // An image on the clipboard is staged, as with Ctrl+V.
    right_click(&mut h, end);
    assert!(pick(&mut h, "Paste Ctrl+V").paste);
    let image = egui::ColorImage::filled([4, 4], egui::Color32::RED);
    h.event(Event::PasteImage(std::sync::Arc::new(image)));
    h.run();
    assert!(has(&h, "Remove image"), "the thumbnail is on the strip");
    assert_eq!(field(&h), "new text");
}

/// SHELL-241: what closes a menu besides Esc and a pick.
#[test]
fn menu_closes_on_tab_wheel_blur_and_a_press_outside() {
    let mut h = window("lucid-dark", WIDE);
    write(&mut h, "hello world");
    let at = on_hello(&h);
    let away = Pos2::new(WIDE.x / 2.0, 150.0);
    for closer in ["Tab", "wheel", "blur", "press"] {
        right_click(&mut h, at);
        assert!(has(&h, "Paste Ctrl+V"), "{closer}: open");
        match closer {
            "Tab" => h.key_press(Key::Tab),
            "wheel" => {
                h.hover_at(away);
                h.event(Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: vec2(0.0, -40.0),
                    phase: TouchPhase::Move,
                    modifiers: Modifiers::NONE,
                    source: egui::MouseWheelSource::Wheel,
                });
            }
            "blur" => h.event(Event::WindowFocused(false)),
            _ => {
                for event in mouse(PointerButton::Primary, away) {
                    h.event(event);
                }
            }
        }
        h.run();
        assert!(!has(&h, "Paste Ctrl+V"), "{closer}: closed");
    }
}

/// Esc takes the menu first and leaves the slash list under it open.
#[test]
fn escape_closes_the_menu_before_the_slash_list() {
    let mut h = window("lucid-dark", WIDE);
    write(&mut h, "/comp");
    assert!(h.query_all_by_label_contains("compact").next().is_some());
    let at = on_hello(&h);
    right_click(&mut h, at);
    assert!(has(&h, "Paste Ctrl+V"));
    h.key_press(Key::Escape);
    h.run();
    assert!(!has(&h, "Paste Ctrl+V"));
    assert!(h.query_all_by_label_contains("compact").next().is_some());
    h.key_press(Key::Escape);
    h.run();
    assert!(h.query_all_by_label_contains("compact").next().is_none());
}

/// The text field of the Timeline window (the sidebar's search has the same words, on the window's
/// own layer).
fn filter_field(h: &Window) -> egui_kittest::Node<'_> {
    h.get_all_by_role(Role::TextInput)
        .find(|n| {
            h.ctx
                .layer_id_at(n.rect().center())
                .is_some_and(|l| l.order == egui::Order::Middle)
        })
        .expect("the Timeline filter")
}

/// The Timeline filter has the menu, and Esc over it closes only the menu.
#[test]
fn timeline_filter_menu_and_escape_order() {
    let mut h = window("lucid-dark", WIDE);
    h.get_by_role_and_label(Role::Button, TOGGLE_TIP).click();
    h.run();
    filter_field(&h).focus();
    h.run();
    filter_field(&h).type_text("alpha");
    h.run();
    let at = filter_field(&h).rect().center();
    right_click(&mut h, at);
    assert!(has(&h, "Select all Ctrl+A"));
    h.key_press(Key::Escape);
    h.run();
    assert!(!has(&h, "Select all Ctrl+A"));
    let filter = filter_field(&h);
    assert_eq!(filter.value().as_deref(), Some("alpha"), "filter kept");
    assert!(filter.accesskit_node().is_focused());
    right_click(&mut h, at);
    pick(&mut h, "Select all Ctrl+A");
    assert_eq!(pick_after_select(&mut h, at), ["alpha"]);
}

fn pick_after_select(h: &mut Window, at: Pos2) -> Vec<String> {
    right_click(h, at);
    pick(h, "Copy Ctrl+C").copied
}

/// SHELL-237, SHELL-239, SHELL-240.
#[test]
fn answer_menu_copies_the_answer_and_the_code_block() {
    let mut h = answered("lucid-dark", WIDE);
    assert!(!has(&h, "Copy answer"));
    let line = h.get_by_label("Last line.").rect().center();
    right_click(&mut h, line);
    assert!(has(&h, "Copy answer"));
    assert!(!has(&h, "Copy Ctrl+C"), "nothing is selected");
    assert!(!has(&h, "Copy code block"), "not in a code block");
    assert_eq!(pick(&mut h, "Copy answer").copied, [ANSWER]);
    assert!(!has(&h, "Copy answer"), "a pick closes the menu");

    let code = h.get_by_label("let x = 1;").rect().center();
    right_click(&mut h, code);
    assert_eq!(pick(&mut h, "Copy code block").copied, ["let x = 1;"]);

    // Esc closes it.
    right_click(&mut h, line);
    h.key_press(Key::Escape);
    h.run();
    assert!(!has(&h, "Copy answer"));

    // A second right click elsewhere moves the menu rather than only closing it.
    right_click(&mut h, line);
    right_click(&mut h, code);
    assert!(has(&h, "Copy code block"));
}

/// A prompt has no whole copy (ctxmenu.ts: only what carries `data-copy-text`), so with nothing
/// selected it has no menu.
#[test]
fn nothing_to_copy_opens_no_menu() {
    let mut h = answered("lucid-dark", WIDE);
    let prompt = h.get_by_label("question").rect().center();
    right_click(&mut h, prompt);
    assert!(!has(&h, "Copy answer"));
    assert!(!has(&h, "Copy Ctrl+C"));
}

/// SHELL-238: the selection is still there, and copyable, after the right click.
#[test]
fn selected_answer_text_survives_the_right_click_and_copies() {
    let mut h = answered("lucid-dark", WIDE);
    let line = h.get_by_label("Alpha bravo charlie delta echo.").rect();
    let from = line.left_center() + vec2(1.0, 0.0);
    drag(&mut h, from, from + vec2(120.0, 0.0));
    let selected = |h: &Window| h.ctx.plugin::<LabelSelectionState>().lock().has_selection();
    assert!(selected(&h), "the drag selects");

    right_click(&mut h, from + vec2(30.0, 0.0));
    assert!(selected(&h), "the right click keeps the highlight");
    h.event(Event::Copy);
    let kept = frames(&mut h).copied;
    assert_eq!(kept.len(), 1);
    let text = kept[0].clone();
    assert!(
        text.starts_with("Alpha") && text.len() < ANSWER.len() / 2,
        "{text}"
    );
    assert_eq!(pick(&mut h, "Copy Ctrl+C").copied, [text]);

    // A plain click drops the selection: no "Copy" for text no longer highlighted.
    for event in mouse(PointerButton::Primary, from) {
        h.event(event);
    }
    h.run();
    right_click(&mut h, from);
    assert!(has(&h, "Copy answer"));
    assert!(!has(&h, "Copy Ctrl+C"));
}

#[test]
fn double_clicked_word_is_offered_for_copy() {
    let mut h = answered("lucid-dark", WIDE);
    let line = h.get_by_label("Last line.").rect();
    let at = line.left_center() + vec2(6.0, 0.0);
    for _ in 0..2 {
        for event in mouse(PointerButton::Primary, at) {
            h.event(event);
            h.step();
        }
    }
    h.run();
    right_click(&mut h, at);
    assert_eq!(pick(&mut h, "Copy Ctrl+C").copied, ["Last"]);
}

/// A selection made in the message box afterwards is not what "Copy" on the thread gives.
#[test]
fn a_selection_in_a_field_does_not_replace_the_one_on_the_thread() {
    let mut h = answered("lucid-dark", WIDE);
    let line = h.get_by_label("Alpha bravo charlie delta echo.").rect();
    let from = line.left_center() + vec2(1.0, 0.0);
    drag(&mut h, from, from + vec2(120.0, 0.0));
    h.event(Event::Copy);
    let on_thread = frames(&mut h).copied;
    write(&mut h, "typed words");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    right_click(&mut h, from + vec2(30.0, 0.0));
    assert_eq!(pick(&mut h, "Copy Ctrl+C").copied, on_thread);
}

/// The other order: the message box holds a selection and the keyboard while the thread is dragged over.
#[test]
fn a_thread_selection_made_over_a_field_selection_is_offered_for_copy() {
    let mut h = answered("lucid-dark", WIDE);
    write(&mut h, "typed words");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    let line = h.get_by_label("Alpha bravo charlie delta echo.").rect();
    let from = line.left_center() + vec2(1.0, 0.0);
    drag(&mut h, from, from + vec2(120.0, 0.0));
    right_click(&mut h, from + vec2(30.0, 0.0));
    let copied = pick(&mut h, "Copy Ctrl+C").copied;
    assert!(
        copied.len() == 1 && copied[0].starts_with("Alpha"),
        "{copied:?}"
    );
}

/// The hover buttons of a short prompt stand at the thread's right edge, clear of its text.
#[test]
fn hover_buttons_stay_clear_of_a_short_prompt() {
    for size in SIZES {
        let mut h = answered("lucid-dark", size);
        let prompt = h.get_by_label("question").rect();
        h.event(Event::PointerMoved(prompt.center()));
        h.run();
        for button in h.query_all_by_label("Copy markdown") {
            let rect = button.rect();
            assert!(!rect.intersects(prompt), "{size:?}: {rect:?} {prompt:?}");
        }
    }
}

/// Both menus at every window size in both themes: inside the window, each row the topmost thing at
/// its center, no overlap.
#[test]
fn menus_fit_every_window_in_both_themes() {
    for theme in ["lucid-dark", "lucid-light"] {
        for size in SIZES {
            let tag = format!("{theme}-{}", size.x);
            let mut h = answered(theme, size);
            write(&mut h, "hello world");
            select_hello(&mut h);
            clean(&h, &tag);
            shot(&mut h, &format!("before-box-{tag}"));
            let at = on_hello(&h);
            right_click(&mut h, at);
            fits(&h, &FIELD_MENU, size, &tag);
            clean(&h, &tag);
            shot(&mut h, &format!("after-box-{tag}"));
            h.key_press(Key::Escape);
            h.run();

            let code = h.get_by_label("let x = 1;").rect().center();
            h.hover_at(code);
            h.run();
            shot(&mut h, &format!("before-answer-{tag}"));
            right_click(&mut h, code);
            fits(&h, &["Copy code block", "Copy answer"], size, &tag);
            clean(&h, &tag);
            shot(&mut h, &format!("after-answer-{tag}"));
        }
    }
}

fn fits(h: &Window, rows: &[&str], size: Vec2, tag: &str) {
    let window = egui::Rect::from_min_size(Pos2::ZERO, size);
    for label in rows {
        let rect = h.get_by_label(label).rect();
        assert!(window.contains_rect(rect), "{tag} {label}: {rect:?}");
        let over = h.ctx.layer_id_at(rect.center()).expect("a layer");
        assert_eq!(
            over.order,
            egui::Order::Foreground,
            "{tag} {label} is on top"
        );
    }
}
