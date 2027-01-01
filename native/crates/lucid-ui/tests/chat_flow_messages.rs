// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Message actions, sent images and keyboard scrolling.

mod chat_fake;
mod chat_flow_fake;
mod lockdown_off;

use chat_flow_fake::*;
use egui::Key;
use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lucid_ui::areas::chat::transcript::Transcript;

#[test]
fn a_reply_is_copied_and_saved_as_markdown() {
    let engine = running(&[
        r#"{"type":"token","text":"**Four.**"}"#,
        r#"{"type":"done"}"#,
    ]);
    let dir = std::env::temp_dir().join(format!("lucid-chat-flow-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let mut h = chat(&engine);
    h.state_mut().area.set_downloads_dir(dir.clone());
    send(&mut h, "what is 2+2");
    // Prompt first, then the reply: both roles carry the two actions.
    let copy: Vec<_> = h.query_all_by_label("Copy markdown").collect();
    assert_eq!(copy.len(), 2);
    copy[1].click();
    h.run();
    assert_eq!(h.state().copied, ["**Four.**"]);
    h.query_all_by_label("Save as .md")
        .nth(1)
        .expect("save")
        .click();
    h.run();
    let path = dir.join("lucid-reply.md");
    assert_eq!(std::fs::read_to_string(&path).expect("saved"), "**Four.**");
    assert_eq!(
        toasts(&h),
        toast("Reply saved", &path.display().to_string())
    );
    std::fs::remove_dir_all(&dir).expect("clean");
}

#[test]
fn a_streaming_reply_has_no_actions_yet() {
    let engine = running(&[r#"{"type":"token","text":"Fo"}"#]);
    let mut h = chat(&engine);
    send(&mut h, "count");
    assert_eq!(
        h.query_all_by_label("Copy markdown").count(),
        1,
        "the prompt's only"
    );
}

#[test]
fn a_sent_image_stays_under_its_prompt() {
    // A 1 by 1 PNG, and bytes that are no picture.
    const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let mut t = Transcript::new();
    t.push_user("look");
    t.set_sent_images([PNG.to_owned(), "data:image/png;base64,aGVsbG8=".to_owned()]);
    let mut h = Harness::builder()
        .with_size(WIDE)
        .build_ui_state(|ui, t: &mut Transcript| drop(t.ui(ui, 0.0)), t);
    h.run();
    assert!(h.query_by_label("attached image").is_some());
    assert!(
        h.query_by_label("attached image (cannot be shown)")
            .is_some()
    );
}

#[test]
fn keys_scroll_the_thread_only_while_nothing_has_the_keyboard() {
    let mut t = Transcript::new();
    t.push_restored("user", "first line");
    for n in 0..60 {
        t.push_restored("assistant", &format!("answer {n}"));
    }
    let mut h = Harness::builder()
        .with_size(Vec2::new(900.0, 500.0))
        .build_ui_state(|ui, t: &mut Transcript| drop(t.ui(ui, 0.0)), t);
    h.run();
    let top = |h: &Harness<'static, Transcript>| h.get_by_label("first line").rect().top();
    let bottom = top(&h);
    h.key_press(Key::PageUp);
    h.run();
    let paged = top(&h);
    assert!(paged > bottom + 200.0, "{bottom} {paged}");
    h.key_press(Key::Home);
    h.run();
    assert!(top(&h) > 0.0, "the first line is in view");
    h.key_press(Key::End);
    h.run();
    assert!((top(&h) - bottom).abs() < 2.0, "back at the end");
}

#[test]
fn a_narrow_column_keeps_the_actions_off_the_first_heading() {
    let engine = running(&[
        r##"{"type":"token","text":"# Rich answer with a heading"}"##,
        r#"{"type":"done"}"#,
    ]);
    let mut h = chat(&engine);
    h.set_size(Vec2::new(430.0, 600.0));
    send(&mut h, "rich answer please");
    let heading = h.get_by_label("Rich answer with a heading").rect();
    for label in ["Copy markdown", "Save as .md"] {
        let button = h.query_all_by_label(label).nth(1).expect(label).rect();
        assert!(
            !button.intersects(heading),
            "{label} {button:?} over {heading:?}"
        );
    }
}
