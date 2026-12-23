// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! How the thread scrolls (`initChatFollow`, `jumpDownOnePage`, `jumpToEnd` in
//! `desktop/renderer/app.ts`): it follows new output, lets the reader go up, and leads back down.

use egui::accesskit::Role;
use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase, Vec2, vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::chat::transcript::Transcript;
use lucid_ui_kit::look::{enable, enabled};
use lucid_ui_kit::theme::{apply, lucid_dark, lucid_light};
use lucid_ui::areas::chat::events::ChatEvent;

const PAGE: &str = "Scroll down one page";
const END: &str = "Scroll to the newest message";

type H = Harness<'static, Transcript>;

fn text(t: &mut Transcript, words: &str) {
    let e = ChatEvent::Token(words.to_owned());
    t.apply(&e);
}

/// A prompt and an answer of `lines` paragraphs, the last one named `last`.
fn long(lines: usize, last: &str) -> Transcript {
    let mut t = Transcript::new();
    t.push_user("Tell me everything");
    let mut all: String = (0..lines).map(|i| format!("Paragraph {i}\n\n")).collect();
    all.push_str(last);
    text(&mut t, &all);
    t
}

fn harness(light: bool, t: Transcript) -> H {
    let mut h = Harness::builder()
        .with_size(Vec2::new(760.0, 500.0))
        .with_step_dt(0.05)
        .build_ui_state(
            move |ui, t: &mut Transcript| {
                if !enabled(ui.ctx()) {
                    enable(ui.ctx());
                    ui.ctx().request_repaint();
                    return;
                }
                apply(ui.ctx(), if light { lucid_light() } else { lucid_dark() });
                t.ui(ui, 0.0);
            },
            t,
        );
    h.run_steps(8);
    h
}

fn wheel(h: &mut H, y: f32) {
    h.hover_at(egui::pos2(300.0, 200.0));
    h.event(Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: vec2(0.0, y),
        phase: TouchPhase::Move,
        source: MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(20);
}

/// Whether a paragraph stands inside the window.
fn seen(h: &H, words: &str) -> bool {
    h.query_by_label(words)
        .is_some_and(|n| n.rect().bottom() <= 500.0 && n.rect().top() >= 0.0)
}

fn shown(h: &H) -> bool {
    h.query_by_role_and_label(Role::Button, END).is_some()
}

#[test]
fn a_thread_opens_on_its_newest_message_and_follows() {
    let mut h = harness(false, long(60, "The end"));
    assert!(seen(&h, "The end"));
    assert!(!shown(&h));
    // More than a window at once: it stays with the newest line.
    let burst: String = (0..40).map(|i| format!("\n\nMore {i}")).collect();
    text(h.state_mut(), &burst);
    h.run_steps(4);
    assert!(seen(&h, "More 39"));

    // Another thread in its place, read from its top before.
    wheel(&mut h, 4000.0);
    *h.state_mut() = long(60, "Another end");
    h.run_steps(4);
    assert!(seen(&h, "Another end"));
}

#[test]
fn scrolling_up_stops_the_follow_until_the_reader_is_back() {
    let mut h = harness(false, long(60, "The end"));
    wheel(&mut h, 600.0);
    assert!(!seen(&h, "The end"));
    assert!(shown(&h));
    text(h.state_mut(), "\n\nNew while reading");
    h.run_steps(4);
    assert!(!seen(&h, "New while reading"));
    // Near the bottom is enough to follow again.
    wheel(&mut h, -9000.0);
    assert!(seen(&h, "New while reading"));
    text(h.state_mut(), "\n\nNewer");
    h.run_steps(4);
    assert!(seen(&h, "Newer"));
    h.run_steps(8);
    assert!(!shown(&h));
}

#[test]
fn the_buttons_go_down_one_page_or_to_the_end() {
    let mut h = harness(false, long(80, "The end"));
    wheel(&mut h, 9000.0);
    assert!(seen(&h, "Paragraph 0"));
    let below = h.get_by_label("Paragraph 9").rect().top();
    h.get_by_role_and_label(Role::Button, PAGE).click();
    h.run_steps(40);
    let moved = below - h.get_by_label("Paragraph 9").rect().top();
    // One window, less a line and 8px.
    assert!((440.0..=500.0).contains(&moved), "{moved}");
    h.get_by_role_and_label(Role::Button, END).click();
    h.run_steps(2);
    assert!(seen(&h, "The end"), "at once");
    text(h.state_mut(), "\n\nAnd on");
    h.run_steps(4);
    assert!(seen(&h, "And on"), "it follows again");
}

#[test]
fn a_sent_prompt_comes_into_view() {
    let mut h = harness(false, long(80, "The end"));
    wheel(&mut h, 9000.0);
    h.state_mut().push_user("Next question");
    h.run_steps(4);
    assert!(seen(&h, "Next question"));
}

#[test]
fn stills() {
    let mut all = SnapshotResults::new();
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    for (light, theme) in [(false, "dark"), (true, "light")] {
        let mut h = harness(light, long(80, "The end"));
        wheel(&mut h, 900.0);
        h.remove_cursor();
        h.run_steps(8);
        let name = format!("APPA-234-after-lucid-{theme}");
        h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
        all.extend(h.take_snapshot_results());
    }
}
