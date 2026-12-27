// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the agent did in the turns of a reopened session: its thinking, its steps and its failed calls.

mod chat_fake;
mod chat_flow_fake;
mod lockdown_off;

use chat_flow_fake::{Chat, Fake, chat, has};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::{Area, AreaCtx, ShellEvent};
use serde_json::{Value, json};

const PAGE: &str = "/api/session?id=";

fn page(messages: &Value, total: usize, steps: &Value) -> String {
    json!({"ok": true, "data": {"messages": messages, "total": total, "steps": steps}}).to_string()
}

fn ask(text: &str, turn: u32) -> Value {
    json!({"role": "user", "text": text, "turn": turn})
}

fn answer(text: &str) -> Value {
    json!({"role": "assistant", "text": text})
}

fn tools(turn: u32, names: &[&str]) -> Value {
    let calls: Vec<Value> = names
        .iter()
        .map(|name| json!({"name": name, "detail": format!("src/{name}.ts")}))
        .collect();
    json!({"turn": turn, "thinking": "", "thinkingTruncated": false, "tools": calls, "fails": []})
}

fn open(h: &mut Harness<'static, Chat>, id: &str) {
    let s = h.state_mut();
    let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine)
        .with_prefs(&*s.prefs);
    let event = ShellEvent::SessionOpened { id: id.to_owned() };
    Area::on_event(&mut s.area, &event, &ctx);
    h.run_steps(6);
}

fn opened(body: &str) -> Harness<'static, Chat> {
    let mut h = chat(&Fake::default().on(PAGE, Ok(body)));
    open(&mut h, "s1");
    h
}

fn press(h: &mut Harness<'static, Chat>, head: &str) {
    h.get_by_role_and_label(Role::DisclosureTriangle, head)
        .click_accesskit();
    h.run_steps(20);
}

fn expanded(h: &Harness<'static, Chat>, head: &str) -> Option<bool> {
    h.get_by_role_and_label(Role::DisclosureTriangle, head)
        .accesskit_node()
        .data()
        .is_expanded()
}

fn top(h: &Harness<'static, Chat>, label: &str) -> f32 {
    h.get_by_label(label).rect().top()
}

/// How many restored blocks the thread shows.
fn restored(h: &Harness<'static, Chat>) -> usize {
    h.query_all_by_role(Role::DisclosureTriangle)
        .filter_map(|n| n.accesskit_node().label())
        .filter(|name| name.contains("restored"))
        .count()
}

#[test]
fn each_turn_shows_its_activity_collapsed_under_its_prompt() {
    const THINKING: &str = "Thinking \u{b7} restored \u{b7} truncated";
    const WINDOW: &str = "2 steps \u{b7} 1 failed \u{b7} restored";
    const THOUGHT: &str = "<b>plan</b> [go](https://example.test)";
    let mut first = tools(1, &["read", "grep"]);
    first["thinking"] = json!(THOUGHT);
    first["thinkingTruncated"] = json!(true);
    first["fails"] = json!([{"tool": "bash", "reason": "tool failed: exit 127",
        "command": "make test", "detail": "command not found: make"}]);
    let messages = json!([
        ask("first question", 1),
        answer("first answer"),
        ask("second question", 2),
        answer("second answer"),
        ask("third question", 3),
        answer("third answer"),
    ]);
    let mut h = opened(&page(&messages, 6, &json!([first, tools(3, &["edit"])])));

    let order = [
        "first question",
        THINKING,
        WINDOW,
        "first answer",
        "second question",
        "second answer",
        "third question",
        "1 step \u{b7} restored",
        "third answer",
    ];
    assert!(
        order.windows(2).all(|w| top(&h, w[0]) < top(&h, w[1])),
        "{:?}",
        order.map(|label| top(&h, label))
    );
    assert_eq!(restored(&h), 3, "the second turn did nothing");
    assert_eq!(expanded(&h, THINKING), Some(false));
    assert_eq!(expanded(&h, WINDOW), Some(false));
    assert!(!has(&h, THOUGHT) && !has(&h, "read \u{b7} src/read.ts"));

    press(&mut h, THINKING);
    assert_eq!(expanded(&h, THINKING), Some(true));
    assert!(has(&h, THOUGHT), "the text as it was written, no markup");
    assert_eq!(h.query_all_by_role(Role::Link).count(), 0);
    press(&mut h, THINKING);
    assert!(!has(&h, THOUGHT));

    press(&mut h, WINDOW);
    for text in [
        "read \u{b7} src/read.ts",
        "grep \u{b7} src/grep.ts",
        "Tool Call Actions \u{b7} failed",
        "bash \u{b7} tool failed: exit 127",
        "$ make test",
        "command not found: make",
    ] {
        assert!(has(&h, text), "{text}");
    }
    assert!(!has(&h, "edit \u{b7} src/edit.ts"), "the other turn's");
}

#[test]
fn a_newer_turn_trails_and_one_off_the_page_is_left_out() {
    let messages = json!([ask("fifth question", 5), answer("fifth answer")]);
    let steps = json!([
        tools(2, &["a", "b", "c"]),
        tools(5, &["read"]),
        tools(6, &["read", "edit"]),
    ]);
    let h = opened(&page(&messages, 10, &steps));
    assert!(has(&h, "Showing the last 2 of 10 messages"));
    assert_eq!(restored(&h), 2);
    let answered = top(&h, "fifth answer");
    assert!(top(&h, "1 step \u{b7} restored") < answered);
    assert!(top(&h, "2 steps \u{b7} restored") > answered);

    // Without a prompt on the page nothing says where a turn belongs.
    let h = opened(&page(&json!([answer("only answer")]), 9, &steps));
    assert!(has(&h, "only answer"));
    assert_eq!(restored(&h), 0);
}

#[test]
fn unreadable_steps_leave_the_conversation() {
    let messages = json!([ask("the question", 1), answer("the answer")]);
    for steps in [
        json!([]),
        json!(null),
        json!("damaged"),
        json!([null, 5, {"turn": 0, "thinking": "x"}, {"turn": "1", "thinking": "x"}, {"turn": 1}]),
    ] {
        let h = opened(&page(&messages, 2, &steps));
        assert!(has(&h, "the question") && has(&h, "the answer"), "{steps}");
        assert_eq!(restored(&h), 0, "{steps}");
    }
    let old = json!({"ok": true, "data": {"messages": messages, "total": 2}}).to_string();
    let h = opened(&old);
    assert!(has(&h, "the answer"));
    assert_eq!(restored(&h), 0);

    // What can be read of a damaged group shows, and no failure goes uncounted.
    let steps = json!([{"turn": 1, "thinking": 4, "tools": "x",
        "fails": [null, {"tool": "bash", "reason": "exit 1"}]}]);
    let mut h = opened(&page(&messages, 2, &steps));
    assert!(has(&h, "the answer"));
    assert_eq!(restored(&h), 1);
    press(&mut h, "2 failed \u{b7} restored");
    assert!(has(&h, "bash \u{b7} exit 1"));
}

#[test]
fn a_session_opened_again_shows_its_steps_before_the_engine_answers() {
    let one = json!([ask("question one", 1), answer("answer one")]);
    let two = json!([ask("question two", 1), answer("answer two")]);
    let engine = Fake::default()
        .on(PAGE, Ok(&page(&one, 2, &json!([tools(1, &["read"])]))))
        .on(PAGE, Ok(&page(&two, 2, &json!([]))));
    let mut h = chat(&engine);
    open(&mut h, "s1");
    assert_eq!(restored(&h), 1);
    open(&mut h, "s2");
    assert!(has(&h, "answer two"));
    assert_eq!(restored(&h), 0);
    // This page is never answered.
    open(&mut h, "s1");
    assert!(has(&h, "answer one"));
    assert_eq!(restored(&h), 1);
}

/// Session `s1` with `page`, opened while its turn still runs a command.
fn opened_running(page: &str) -> Harness<'static, Chat> {
    let status = json!({"ok": true,
        "data": {"running": true, "sessionId": "s1", "turnId": "t9", "startedAt": 0}});
    let snapshot = json!({"type": "turn-snapshot", "snapshot": {"turnId": "t9", "running": true,
        "sessionId": "s1", "startedAt": 0, "pending": [], "text": "so far", "prompt": "now"}});
    let tool = json!({"type": "tool", "id": "c1", "name": "bash", "detail": "cargo test"});
    let engine = Fake::default()
        .on(PAGE, Ok(page))
        .on("/api/chat/status", Ok(&status.to_string()))
        .on("/api/chat/attach", Ok(&format!("{snapshot}\n{tool}")));
    let mut h = chat(&engine);
    open(&mut h, "s1");
    h
}

#[test]
fn a_running_turn_shows_only_its_live_steps() {
    const OLDER: &str = "2 steps \u{b7} restored";
    let steps = json!([tools(1, &["read", "grep"]), tools(2, &["edit"])]);
    let live = |h: &Harness<'static, Chat>| {
        h.query_all_by_role_and_label(Role::DisclosureTriangle, "cargo test")
            .count()
    };

    // With and without a part of the answer in the transcript.
    let mut messages = vec![ask("before", 1), answer("done before"), ask("now", 2)];
    for _ in 0..2 {
        let h = opened_running(&page(&json!(messages), messages.len(), &steps));
        assert!(has(&h, "so far"), "the live turn");
        assert_eq!(live(&h), 1);
        assert_eq!(restored(&h), 1, "the older turn's only");
        assert!(top(&h, "before") < top(&h, OLDER));
        assert!(top(&h, OLDER) < top(&h, "done before"));
        messages.push(answer("part"));
    }

    // Its prompt is not in the transcript yet: the turn before stays whole.
    let messages = json!([ask("before", 1), answer("done before")]);
    let h = opened_running(&page(&messages, 2, &steps));
    assert_eq!(live(&h), 1);
    assert_eq!(restored(&h), 1);
    assert!(has(&h, OLDER) && has(&h, "done before"));
}
