// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A long conversation: only what stands near the window is drawn, and nobody notices. A screen reader
//! finds every message, a text selection reaches over what is out of sight, the thread keeps its
//! length, and nothing that moves asks for frames while it is scrolled away.

use std::time::Duration;

use egui::accesskit::Role;
use egui::{
    Context, Event, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, TouchPhase, Vec2,
    pos2, vec2,
};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lucid_ui::areas::chat::events::ChatEvent;
use lucid_ui::areas::chat::transcript::Transcript;

const SIZE: Vec2 = Vec2::new(1100.0, 700.0);
const TURNS: usize = 60;

fn event(raw: &str) -> ChatEvent {
    ChatEvent::parse(raw).expect("an event")
}

fn settled(turns: usize) -> Transcript {
    let mut t = Transcript::new();
    for i in 0..turns {
        t.push_user(format!("Question {i}"));
        t.apply(&ChatEvent::Token(format!("Answer number {i} of them.")));
        t.apply(&event(r#"{"type":"done"}"#));
    }
    t
}

fn thread(t: Transcript) -> Harness<'static, Transcript> {
    let mut h = Harness::builder()
        .with_size(SIZE)
        .with_max_steps(40)
        .build_ui_state(
            |ui, t: &mut Transcript| {
                t.ui(ui, 0.0);
            },
            t,
        );
    h.run();
    h
}

fn wheel_event(up: f32) -> Event {
    Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: vec2(0.0, up),
        modifiers: Modifiers::NONE,
        phase: TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
    }
}

fn wheel(h: &mut Harness<'static, Transcript>, up: f32) {
    h.hover_at(pos2(550.0, 350.0));
    h.event(wheel_event(up));
    h.run();
}

/// Where the text is drawn, `None` when no node has it.
fn at(h: &Harness<'static, Transcript>, text: &str) -> Option<egui::Rect> {
    h.query_by_label(text).map(|n| n.rect())
}

#[test]
fn only_what_is_near_the_window_is_drawn() {
    let mut h = thread(settled(TURNS));
    let drawn = h.state().drawn();
    assert!(drawn < 40, "{drawn} of {} entries drawn", TURNS * 2);
    // Every message is there for a screen reader, in its order.
    let mut last = f32::NEG_INFINITY;
    for i in 0..TURNS {
        let y = at(&h, &format!("Answer number {i} of them."))
            .unwrap_or_else(|| panic!("answer {i} is not told"))
            .top();
        assert!(
            y > last,
            "answer {i} stands at {y}, the one before at {last}"
        );
        last = y;
    }
    // Scrolling keeps the distance between two messages, whether or not they are drawn. A drawn one
    // rounds to whole pixels, so some may come and go over the whole thread.
    let span = |h: &Harness<'static, Transcript>| {
        let y = |i: usize| at(h, &format!("Question {i}")).map_or(f32::NAN, |r| r.top());
        y(TURNS - 1) - y(0)
    };
    let before = span(&h);
    wheel(&mut h, 100_000.0);
    let first = at(&h, "Question 0").expect("the first message");
    assert!(first.top() > 0.0 && first.top() < 100.0, "{first:?}");
    assert!(
        (span(&h) - before).abs() < 5.0,
        "{} then {before}",
        span(&h)
    );
    assert!(h.state().drawn() < 40);
    wheel(&mut h, -100_000.0);
    let end = at(&h, "Answer number 59 of them.").expect("the last answer");
    assert!(end.bottom() < SIZE.y, "{end:?}");
}

#[test]
fn a_new_width_measures_the_thread_again() {
    let mut t = settled(2);
    let long = "word ".repeat(400);
    t.push_user("Long one");
    t.apply(&ChatEvent::Token(long.trim().to_owned()));
    t.apply(&event(r#"{"type":"done"}"#));
    for i in 0..TURNS {
        t.push_user(format!("Later {i}"));
    }
    let mut h = thread(t);
    let gap = |h: &Harness<'static, Transcript>| {
        let y = |s: &str| at(h, s).map_or(f32::NAN, |r| r.top());
        y("Later 0") - y("Long one")
    };
    let wide = gap(&h);
    h.set_size(vec2(600.0, 700.0));
    h.run();
    let narrow = gap(&h);
    assert!(narrow > wide + 100.0, "{wide} then {narrow}");
}

/// Draws frames without a harness, to see what each one gives back.
struct Bare {
    ctx: Context,
    thread: Transcript,
    time: f64,
}

impl Bare {
    fn new(thread: Transcript) -> Self {
        let mut b = Self {
            ctx: Context::default(),
            thread,
            time: 0.0,
        };
        for _ in 0..4 {
            b.frame(Vec::new());
        }
        b
    }

    /// One frame: how long until the next one, and what was copied.
    fn frame(&mut self, events: Vec<Event>) -> (Duration, Option<String>) {
        self.time += 0.05;
        let input = RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, SIZE)),
            time: Some(self.time),
            focused: true,
            events,
            ..RawInput::default()
        };
        let thread = &mut self.thread;
        let mut out = self.ctx.run_ui(input, |ui| {
            thread.ui(ui, 0.0);
        });
        out.textures_delta.clear();
        let next = out.viewport_output.values().map(|v| v.repaint_delay).min();
        let copied = out
            .platform_output
            .commands
            .into_iter()
            .find_map(|c| match c {
                egui::OutputCommand::CopyText(t) => Some(t),
                _ => None,
            });
        (next.expect("a viewport"), copied)
    }

    fn wheel(&mut self, at: Pos2, up: f32) {
        self.frame(vec![Event::PointerMoved(at), wheel_event(up)]);
        for _ in 0..12 {
            self.frame(Vec::new());
        }
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the state of the button, as egui has it"
    )]
    fn press(&mut self, pos: Pos2, pressed: bool) {
        self.frame(vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            },
        ]);
    }
}

#[test]
fn a_selection_reaches_over_what_is_out_of_sight() {
    let seen = thread(settled(TURNS));
    let last = at(&seen, "Answer number 59 of them.").expect("the last answer");
    let mut b = Bare::new(settled(TURNS));
    // From the last answer up, scrolling some windows while the button is held.
    b.press(last.center(), true);
    let x = last.center().x;
    let up = pos2(x, 200.0);
    b.frame(vec![Event::PointerMoved(pos2(x, 400.0))]);
    b.frame(vec![Event::PointerMoved(up)]);
    for _ in 0..12 {
        b.wheel(up, 250.0);
    }
    b.press(up, false);
    assert!(b.thread.drawn() < TURNS * 2, "the rest is left out");
    let (_, copied) = b.frame(vec![Event::Copy]);
    let copied = copied.expect("something was copied");
    let has = |i: usize| copied.contains(&format!("number {i} of them"));
    let first = (0..TURNS).find(|i| has(*i)).expect("an answer");
    assert!(first < 50, "the selection starts at answer {first}");
    let end = (0..TURNS).rfind(|i| has(*i)).expect("an answer");
    assert!(end >= TURNS - 3, "the selection ends at answer {end}");
    assert!(
        (first..=end).all(has),
        "an answer between {first} and {end} is missing"
    );
}

#[test]
fn a_turn_that_runs_out_of_sight_asks_for_no_animation() {
    let mut t = settled(TURNS);
    t.push_user("Run it");
    t.apply(&event(
        r#"{"type":"tool","id":"c1","name":"bash","detail":"cargo test"}"#,
    ));
    let mut b = Bare::new(t);
    for _ in 0..200 {
        b.frame(Vec::new());
    }
    let (next, _) = b.frame(Vec::new());
    assert!(
        next <= Duration::from_millis(60),
        "in sight it moves: {next:?}"
    );
    b.wheel(pos2(550.0, 350.0), 5_000.0);
    for _ in 0..200 {
        b.frame(Vec::new());
    }
    let (next, _) = b.frame(Vec::new());
    assert!(next >= Duration::from_secs(1), "{next:?}");
}

#[test]
fn the_next_conversation_starts_with_its_own_folds() {
    let chat = || {
        let mut t = Transcript::new();
        t.push_user("Look");
        t.apply(&event(
            r#"{"type":"tool","id":"c1","name":"read","detail":"read src/a.ts"}"#,
        ));
        t.apply(&ChatEvent::Token("Done.".to_owned()));
        t.apply(&event(r#"{"type":"done"}"#));
        t
    };
    let mut h = thread(chat());
    let open = |h: &Harness<'static, Transcript>| h.query_by_label_contains("src/a.ts").is_some();
    assert!(!open(&h));
    h.get_by_role(Role::DisclosureTriangle).click();
    h.run();
    assert!(open(&h));
    *h.state_mut() = chat();
    h.run();
    assert!(!open(&h), "the fold of the old conversation");
}

/// The keyboard focus stays on its own message while others scroll in and out of the drawn part.
#[test]
fn enter_acts_on_the_focused_message_after_scrolling() {
    let mut t = Transcript::new();
    for i in 0..TURNS {
        t.push_user(format!("Question {i}"));
        t.apply(&event(&format!(
            r#"{{"type":"tool","id":"c{i}","name":"read","detail":"read src/file{i}.ts"}}"#
        )));
        // Every third answer is longer, so that the messages do not all draw the same parts.
        let more = if i % 3 == 0 {
            "\n\n```ts\nlet x = 1;\n```"
        } else {
            ""
        };
        t.apply(&ChatEvent::Token(format!(
            "Answer number {i} of them.{more}"
        )));
        t.apply(&event(r#"{"type":"done"}"#));
    }
    let mut h = thread(t);
    let folds =
        |h: &Harness<'static, Transcript>| h.query_all_by_role(Role::DisclosureTriangle).count();
    assert!(folds(&h) < TURNS, "most messages are left out");
    // The fold of the last turn but two: drawn, and it stays so while the thread moves.
    let fold = h
        .query_all_by_role(Role::DisclosureTriangle)
        .rev()
        .nth(2)
        .expect("a fold");
    fold.focus();
    h.run();
    for up in [300.0, 1_500.0, 4_000.0, -2_000.0] {
        wheel(&mut h, up);
    }
    h.key_press(egui::Key::Enter);
    h.run();
    let open: Vec<usize> = (0..TURNS)
        .filter(|i| {
            h.query_by_label_contains(&format!("src/file{i}.ts"))
                .is_some()
        })
        .collect();
    assert_eq!(open, [TURNS - 3]);
}
