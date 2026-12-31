// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Prompts that wait to be sent, over time: a guest's when the share ends, and the pictures and
//! files that belong to one.

use std::cell::RefCell;
use std::collections::VecDeque;

use super::ChatArea;
use super::cards::{HeldPress, Press};
use super::composer::attachments::{Attachment, accept_attachment};
use super::composer::kinds::StagedAttachment;
use super::parts::guest::{GuestPrompt, GuestsGone, GuestsHold};
use crate::areas::settings::security::net_status::{NetView, Readiness};
use crate::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, EngineStream, Requests,
    ShellEvent, StreamCall,
};
use crate::shell::AtRisk;

/// How a scripted turn goes. With no script left it is answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    NoResponse,
    NoAccount,
    NotStarted,
    Runs,
}

#[derive(Debug, PartialEq, Eq)]
struct Sent {
    text: String,
    from: Option<String>,
    pictures: usize,
    files: Vec<String>,
}

#[derive(Default)]
struct Script {
    turns: RefCell<VecDeque<Turn>>,
    sent: RefCell<Vec<Sent>>,
    /// `/api/setConfig`, not answered yet.
    switch: RefCell<Option<EngineReply>>,
}

impl std::fmt::Debug for Script {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Script").finish_non_exhaustive()
    }
}

impl Script {
    fn of(turns: &[Turn]) -> Self {
        Self {
            turns: RefCell::new(turns.iter().copied().collect()),
            ..Self::default()
        }
    }

    fn texts(&self) -> Vec<String> {
        self.sent.borrow().iter().map(|s| s.text.clone()).collect()
    }
}

impl Engine for Script {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        match call.path.as_str() {
            "/api/setConfig" => *self.switch.borrow_mut() = Some(reply),
            "/api/chat/status" => reply(Ok(r#"{"ok":true,"data":{"running":false}}"#.to_owned())),
            _ => {}
        }
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        let StreamCall::Send(p) = call else {
            panic!("not scripted");
        };
        self.sent.borrow_mut().push(Sent {
            text: p.text,
            from: p.from,
            pictures: p.images.len(),
            files: p.attachments,
        });
        let (stream, sink) = EngineStream::new();
        let event = |v: serde_json::Value| sink.push(lucid_api::ChatEvent::from_value(v));
        match self.turns.borrow_mut().pop_front() {
            Some(Turn::Runs) => return stream,
            Some(Turn::NotStarted) => {
                sink.finish(Err(EngineError::NotStarted));
                return stream;
            }
            Some(Turn::NoAccount) => {
                event(
                    serde_json::json!({ "type": "error", "message": "No xAI account is in use." }),
                );
                return stream;
            }
            Some(Turn::NoResponse) => {
                event(serde_json::json!({ "type": "no-response", "model": "a/one" }));
            }
            None => {}
        }
        event(serde_json::json!({ "type": "done" }));
        stream
    }
}

fn link(q: &Requests, state: &str) {
    let stable = state == "online";
    let view = NetView::from_json(&serde_json::json!({ "state": state, "stable": stable }));
    q.set_net(
        view.as_ref(),
        Readiness {
            engine: true,
            network: stable,
            models: true,
            settings: true,
        },
    );
}

fn picture(id: &str) -> Attachment {
    accept_attachment(&[], "data:image/png;base64,iVBORw0KGgo=", id, None).expect("a picture")
}

fn file(id: &str) -> StagedAttachment {
    StagedAttachment::from_json(&serde_json::json!({ "id": id, "name": format!("{id}.md") }))
        .expect("a file")
}

fn attach(chat: &mut ChatArea, pictures: &[&str], files: &[&str]) {
    chat.composer
        .put_back_images(pictures.iter().map(|id| picture(id)).collect());
    let files: Vec<_> = files.iter().map(|id| file(id)).collect();
    chat.composer.tray_mut().restore(&files);
}

fn guest(chat: &mut ChatArea, ctx: &AreaCtx<'_>, text: &str) {
    let prompt = GuestPrompt {
        from: "Ana".into(),
        text: text.into(),
        images: Vec::new(),
    };
    Area::on_event(chat, &ShellEvent::of(prompt), ctx);
    frames(chat, ctx);
}

/// A few frames, and what the message box does at the end of a turn.
fn frames(chat: &mut ChatArea, ctx: &AreaCtx<'_>) {
    for _ in 0..4 {
        chat.background(ctx);
        // The composer's own draw does this with a window.
        chat.composer.tray_mut().drain(ctx.engine());
        if chat.turn_done && !chat.busy() {
            chat.turn_done = false;
            chat.release_held(ctx, 0.0);
        }
    }
}

/// What the message box holds: text, pictures, files.
fn draft(chat: &mut ChatArea) -> (String, usize, Vec<String>) {
    let pictures = chat.composer.images().len();
    let files = chat.composer.tray_mut().ids();
    (chat.composer.text().to_owned(), pictures, files)
}

/// What each staged prompt holds.
fn staged(chat: &ChatArea) -> Vec<(String, usize, Vec<String>)> {
    let files = |q: &super::QueueEntry| q.files.iter().map(|f| f.id.clone()).collect();
    chat.staged()
        .iter()
        .map(|q| (q.text.clone(), q.atts.len(), files(q)))
        .collect()
}

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|&s| s.to_owned()).collect()
}

macro_rules! setup {
    ($engine:ident, $q:ident, $ctx:ident, $chat:ident, $turns:expr) => {
        let $engine = Script::of($turns);
        let $q = Requests::default();
        let $ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &$q, &$engine);
        let mut $chat = ChatArea::default();
    };
}

#[test]
fn a_guests_prompt_that_waits_for_the_link_does_not_go_after_the_share_ended() {
    setup!(engine, q, ctx, chat, &[Turn::NoResponse]);
    link(&q, "offline");
    guest(&mut chat, &ctx, "clean up");
    assert_eq!(Area::at_risk(&chat), [AtRisk::Resend], "it waits");
    Area::on_event(&mut chat, &ShellEvent::of(GuestsGone), &ctx);
    assert!(Area::at_risk(&chat).is_empty(), "nothing waits any more");
    let toasts = q.take_toasts();
    assert!(
        toasts
            .iter()
            .any(|t| t.title == "Waiting guest prompts were dropped"),
        "{toasts:?}"
    );
    link(&q, "online");
    frames(&mut chat, &ctx);
    assert_eq!(engine.texts(), ["clean up"]);
}

/// A picture of a held prompt with its own picture and file, for a look: `HELD_SHOT=<file.png>`.
#[test]
fn a_held_prompt_shows_its_pictures_and_files() {
    let mut chat = ChatArea::default();
    let engine = Script::of(&[]);
    let q = Requests::default();
    link(&q, "offline");
    let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &engine);
    let ink = image::RgbaImage::from_pixel(160, 90, image::Rgba([90, 140, 220, 255]));
    let mut png = std::io::Cursor::new(Vec::new());
    ink.write_to(&mut png, image::ImageFormat::Png)
        .expect("a PNG");
    let url = format!(
        "data:image/png;base64,{}",
        super::composer::tray::base64(png.get_ref())
    );
    let shot = accept_attachment(&[], &url, "shot.png", None).expect("a picture");
    chat.composer.put_back_images(vec![shot]);
    attach(&mut chat, &[], &["notes"]);
    chat.send_typed("Compare the picture with the notes".into(), &ctx, 0.0);
    assert!(chat.composer.tray_mut().items().is_empty());
    chat.composer.set_text("a newer draft");
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(900.0, 640.0))
        .build_ui(|ui| {
            lucid_ui_kit::theme::apply(ui.ctx(), lucid_ui_kit::theme::lucid_dark());
            egui::Panel::bottom("composer").show(ui, |ui| chat.composer_ui(ui, &ctx));
            egui::CentralPanel::default().show(ui, |ui| Area::ui(&mut chat, ui, &ctx));
        });
    for _ in 0..8 {
        h.step();
    }
    let shown = egui_kittest::kittest::Queryable::query_all_by_label_contains(&h, "notes.md");
    assert!(shown.count() > 0);
    if let Ok(file) = std::env::var("HELD_SHOT") {
        h.render().expect("render").save(file).expect("save");
    }
}

#[test]
fn the_users_own_prompt_still_waits_for_the_link_after_the_share_ended() {
    setup!(engine, q, ctx, chat, &[Turn::NoResponse]);
    link(&q, "offline");
    // Sent as a queued prompt is, past the offline hold.
    link(&q, "online");
    chat.send("mine".into(), &ctx, 0.0);
    link(&q, "offline");
    frames(&mut chat, &ctx);
    Area::on_event(&mut chat, &ShellEvent::of(GuestsGone), &ctx);
    link(&q, "online");
    frames(&mut chat, &ctx);
    assert_eq!(engine.texts(), ["mine", "mine"]);
}

#[test]
fn a_guests_prompt_waits_while_the_share_is_being_stopped() {
    setup!(engine, q, ctx, chat, &[Turn::NoResponse]);
    link(&q, "offline");
    guest(&mut chat, &ctx, "clean up");
    Area::on_event(&mut chat, &ShellEvent::of(GuestsHold(true)), &ctx);
    link(&q, "online");
    frames(&mut chat, &ctx);
    assert_eq!(engine.texts(), ["clean up"], "the share is stopping");
    Area::on_event(&mut chat, &ShellEvent::of(GuestsHold(false)), &ctx);
    frames(&mut chat, &ctx);
    assert_eq!(engine.texts(), ["clean up", "clean up"], "the stop failed");
}

#[test]
fn a_guests_turn_that_fails_after_the_share_ended_is_not_sent_again() {
    setup!(engine, q, ctx, chat, &[Turn::NoResponse]);
    let prompt = GuestPrompt {
        from: "Ana".into(),
        text: "clean up".into(),
        images: Vec::new(),
    };
    Area::on_event(&mut chat, &ShellEvent::of(prompt), &ctx);
    chat.background(&ctx);
    assert!(chat.busy(), "its turn runs");
    Area::on_event(&mut chat, &ShellEvent::of(GuestsGone), &ctx);
    link(&q, "offline");
    frames(&mut chat, &ctx);
    link(&q, "online");
    frames(&mut chat, &ctx);
    assert_eq!(engine.texts(), ["clean up"]);
}

#[test]
fn a_switch_answered_after_the_share_ended_does_not_send_the_guests_prompt_again() {
    setup!(engine, q, ctx, chat, &[Turn::NoResponse]);
    guest(&mut chat, &ctx, "clean up");
    let turn = *chat.turns.keys().next().expect("a turn");
    chat.card_press(turn, &Press::Switch("b/two".into()), &ctx, 1.0);
    Area::on_event(&mut chat, &ShellEvent::of(GuestsGone), &ctx);
    let reply = engine.switch.take().expect("the switch was asked");
    reply(Ok(
        r#"{"ok":true,"data":[{"id":"model","currentValue":"b/two","options":[]}]}"#.to_owned(),
    ));
    frames(&mut chat, &ctx);
    assert_eq!(engine.texts(), ["clean up"]);
}

#[test]
fn a_guests_prompt_held_offline_does_not_go_after_the_share_ended() {
    setup!(engine, q, ctx, chat, &[Turn::NoResponse]);
    guest(&mut chat, &ctx, "clean up");
    link(&q, "offline");
    let turn = *chat.turns.keys().next().expect("a turn");
    chat.card_press(turn, &Press::Switch("b/two".into()), &ctx, 1.0);
    let reply = engine.switch.take().expect("the switch was asked");
    reply(Ok(
        r#"{"ok":true,"data":[{"id":"model","currentValue":"b/two","options":[]}]}"#.to_owned(),
    ));
    frames(&mut chat, &ctx);
    assert_eq!(Area::at_risk(&chat), [AtRisk::Held]);
    Area::on_event(&mut chat, &ShellEvent::of(GuestsGone), &ctx);
    link(&q, "online");
    frames(&mut chat, &ctx);
    assert_eq!(engine.texts(), ["clean up"]);
}

#[test]
fn a_guests_refused_prompt_does_not_go_by_itself_after_the_share_ended() {
    setup!(engine, q, ctx, chat, &[Turn::NoAccount]);
    chat.composer.set_text("my draft");
    guest(&mut chat, &ctx, "clean up");
    assert_eq!(staged(&chat), [("clean up".to_owned(), 0, Vec::new())]);
    Area::on_event(&mut chat, &ShellEvent::of(GuestsGone), &ctx);
    chat.composer.set_text("");
    chat.send("mine".into(), &ctx, 0.0);
    frames(&mut chat, &ctx);
    assert_eq!(engine.texts(), ["clean up", "mine"]);
}

#[test]
fn a_guests_refused_prompt_rests_while_the_share_is_being_stopped() {
    setup!(engine, q, ctx, chat, &[Turn::NoAccount]);
    chat.composer.set_text("my draft");
    guest(&mut chat, &ctx, "clean up");
    Area::on_event(&mut chat, &ShellEvent::of(GuestsHold(true)), &ctx);
    chat.composer.set_text("");
    chat.send("mine".into(), &ctx, 0.0);
    frames(&mut chat, &ctx);
    assert_eq!(engine.texts(), ["clean up", "mine"]);
    // The share goes on: it follows the next turn, as any staged prompt.
    Area::on_event(&mut chat, &ShellEvent::of(GuestsHold(false)), &ctx);
    chat.send("more".into(), &ctx, 1.0);
    frames(&mut chat, &ctx);
    assert_eq!(engine.texts(), ["clean up", "mine", "more", "clean up"]);
}

#[test]
fn a_held_prompt_leaves_with_its_own_pictures_and_files() {
    setup!(engine, q, ctx, chat, &[]);
    link(&q, "offline");
    attach(&mut chat, &["a"], &["f1"]);
    chat.send_typed("look".into(), &ctx, 0.0);
    assert_eq!(draft(&mut chat), (String::new(), 0, Vec::new()));
    assert!(
        chat.composer.tray_mut().items().is_empty(),
        "its files left the box with it"
    );
    chat.composer.set_text("newer");
    attach(&mut chat, &["b", "c"], &["f2"]);
    link(&q, "online");
    frames(&mut chat, &ctx);
    let sent = engine.sent.borrow();
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].pictures, sent[0].files.clone()), (1, ids(&["f1"])));
    assert_eq!(draft(&mut chat), ("newer".to_owned(), 2, ids(&["f2"])));
}

#[test]
fn a_held_prompt_sent_again_takes_its_pictures_and_files_along() {
    setup!(engine, q, ctx, chat, &[]);
    link(&q, "offline");
    attach(&mut chat, &["a"], &["f1"]);
    chat.send_typed("look".into(), &ctx, 0.0);
    // Back, but not stable yet: the held one still waits.
    link(&q, "checking");
    chat.send_typed("look".into(), &ctx, 1.0);
    link(&q, "online");
    frames(&mut chat, &ctx);
    let sent = engine.sent.borrow();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!((sent[0].pictures, sent[0].files.clone()), (1, ids(&["f1"])));
}

#[test]
fn the_same_words_with_other_pictures_are_another_prompt() {
    setup!(engine, q, ctx, chat, &[]);
    link(&q, "offline");
    attach(&mut chat, &["a"], &["f1"]);
    chat.send_typed("look".into(), &ctx, 0.0);
    attach(&mut chat, &["b", "c"], &["f2"]);
    chat.send_typed("look".into(), &ctx, 0.0);
    link(&q, "online");
    frames(&mut chat, &ctx);
    frames(&mut chat, &ctx);
    let sent = engine.sent.borrow();
    let went: Vec<_> = sent.iter().map(|s| (s.pictures, s.files.clone())).collect();
    assert_eq!(went, [(1, ids(&["f1"])), (2, ids(&["f2"]))]);
}

#[test]
fn a_stopped_prompt_goes_behind_a_newer_draft_with_its_pictures_and_files() {
    setup!(engine, q, ctx, chat, &[]);
    link(&q, "offline");
    attach(&mut chat, &["a"], &["f1"]);
    chat.send_typed("look".into(), &ctx, 0.0);
    chat.composer.set_text("newer");
    attach(&mut chat, &["b", "c"], &["f2"]);
    chat.held_press(HeldPress::Stop(0), &ctx, 1.0);
    frames(&mut chat, &ctx);
    assert_eq!(draft(&mut chat), ("newer".to_owned(), 2, ids(&["f2"])));
    assert_eq!(staged(&chat), [("look".to_owned(), 1, ids(&["f1"]))]);
    // Stopped: it goes only when the user sends it.
    link(&q, "online");
    chat.composer.set_text("");
    drop(chat.composer.take_images());
    chat.composer.tray_mut().clear();
    chat.send_typed("other".into(), &ctx, 2.0);
    frames(&mut chat, &ctx);
    assert_eq!(engine.texts(), ["other"]);
}

#[test]
fn a_stopped_prompt_with_a_file_comes_back_whole() {
    setup!(engine, q, ctx, chat, &[]);
    link(&q, "offline");
    attach(&mut chat, &["a"], &["f1"]);
    chat.send_typed("look".into(), &ctx, 0.0);
    chat.held_press(HeldPress::Stop(0), &ctx, 1.0);
    frames(&mut chat, &ctx);
    assert_eq!(draft(&mut chat), ("look".to_owned(), 1, ids(&["f1"])));
    assert_eq!(engine.texts(), [""; 0]);
}

#[test]
fn stopping_one_of_two_held_prompts_leaves_the_other_with_its_own() {
    setup!(engine, q, ctx, chat, &[]);
    link(&q, "offline");
    attach(&mut chat, &["a"], &["f1"]);
    chat.send_typed("one".into(), &ctx, 0.0);
    attach(&mut chat, &["b", "c"], &["f2"]);
    chat.send_typed("two".into(), &ctx, 0.0);
    chat.held_press(HeldPress::Stop(0), &ctx, 1.0);
    frames(&mut chat, &ctx);
    assert_eq!(draft(&mut chat), ("one".to_owned(), 1, ids(&["f1"])));
    // Gone from the thread: it is not there and in the box.
    chat.held_press(HeldPress::Stop(1), &ctx, 1.0);
    link(&q, "online");
    frames(&mut chat, &ctx);
    let sent = engine.sent.borrow();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(
        (&*sent[0].text, sent[0].pictures, sent[0].files.clone()),
        ("two", 2, ids(&["f2"]))
    );
}

#[test]
fn held_prompts_come_back_whole_when_the_session_changes() {
    setup!(engine, q, ctx, chat, &[]);
    link(&q, "offline");
    attach(&mut chat, &["a"], &["f1"]);
    chat.send_typed("one".into(), &ctx, 0.0);
    attach(&mut chat, &["b", "c"], &["f2"]);
    chat.send_typed("two".into(), &ctx, 0.0);
    chat.composer.set_text("newer");
    Area::on_event(&mut chat, &ShellEvent::SessionReset, &ctx);
    frames(&mut chat, &ctx);
    assert_eq!(draft(&mut chat), ("newer".to_owned(), 0, Vec::new()));
    assert_eq!(
        staged(&chat),
        [
            ("one".to_owned(), 1, ids(&["f1"])),
            ("two".to_owned(), 2, ids(&["f2"]))
        ]
    );
    assert_eq!(engine.texts(), [""; 0]);
}

#[test]
fn a_prompt_that_was_not_sent_keeps_its_files_behind_a_newer_draft() {
    for refusal in [Turn::NotStarted, Turn::NoAccount] {
        setup!(engine, q, ctx, chat, &[refusal]);
        attach(&mut chat, &["a"], &["f1"]);
        chat.send("look".into(), &ctx, 0.0);
        chat.composer.set_text("newer");
        frames(&mut chat, &ctx);
        assert_eq!(engine.texts(), ["look"]);
        assert_eq!(draft(&mut chat), ("newer".to_owned(), 0, Vec::new()));
        assert_eq!(
            staged(&chat),
            [("look".to_owned(), 1, ids(&["f1"]))],
            "{refusal:?}"
        );
        drop(q);
    }
}

#[test]
fn a_prompt_that_was_not_sent_comes_back_with_its_files() {
    for refusal in [Turn::NotStarted, Turn::NoAccount] {
        setup!(engine, q, ctx, chat, &[refusal]);
        attach(&mut chat, &["a"], &["f1"]);
        chat.send("look".into(), &ctx, 0.0);
        frames(&mut chat, &ctx);
        assert_eq!(
            draft(&mut chat),
            ("look".to_owned(), 1, ids(&["f1"])),
            "{refusal:?}"
        );
        assert_eq!(staged(&chat), []);
        drop(q);
    }
}

#[test]
fn a_held_prompt_the_engine_never_took_comes_back_with_its_files() {
    setup!(engine, q, ctx, chat, &[Turn::NotStarted, Turn::Runs]);
    link(&q, "offline");
    attach(&mut chat, &["a"], &["f1"]);
    chat.send_typed("look".into(), &ctx, 0.0);
    link(&q, "online");
    frames(&mut chat, &ctx);
    assert_eq!(engine.texts(), ["look"]);
    assert_eq!(draft(&mut chat), ("look".to_owned(), 1, ids(&["f1"])));
}
