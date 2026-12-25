// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The scripted engine and the chat harness the `chat_flow_*` tests share. Each test file uses a part
//! of it.

#![allow(dead_code, unused_imports, reason = "each test file uses its own part")]

use std::collections::VecDeque;
use std::fmt;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use crate::chat_fake::stream_over;
use egui::accesskit::Role;
use egui::{Key, OutputCommand, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::chat::ChatArea;
use lucid_ui::areas::chat::transcript::Transcript;
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, EngineStream, MemPrefs, Requests,
    StreamCall, UiPrefs,
};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::widgets::ToastOpts;

pub(crate) const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
pub(crate) const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);

pub(crate) type Scripted = Vec<(&'static str, VecDeque<Result<String, String>>)>;

/// Answers each call with the next scripted reply for its path; a path with none left never
/// answers.
#[derive(Default, Clone)]
pub(crate) struct Fake {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    replies: Arc<Mutex<Scripted>>,
    held: Arc<Mutex<Vec<EngineReply>>>,
}

impl fmt::Debug for Fake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Fake")
    }
}

impl Fake {
    pub(crate) fn on(self, path: &'static str, reply: Result<&str, &str>) -> Self {
        let reply = reply.map(str::to_owned).map_err(str::to_owned);
        {
            let mut all = self.replies.lock().expect("lock");
            match all.iter_mut().find(|(p, _)| *p == path) {
                Some((_, q)) => q.push_back(reply),
                None => all.push((path, VecDeque::from([reply]))),
            }
        }
        self
    }

    pub(crate) fn bodies(&self, path: &str) -> Vec<String> {
        self.calls
            .lock()
            .expect("lock")
            .iter()
            .filter(|c| c.path == path)
            .map(|c| c.body.clone().unwrap_or_default())
            .collect()
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = crate::lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        let path = call.path.clone();
        self.calls.lock().expect("lock").push(call);
        let next = self
            .replies
            .lock()
            .expect("lock")
            .iter_mut()
            .find(|(p, _)| path.starts_with(*p))
            .and_then(|(_, q)| q.pop_front());
        match next {
            Some(r) => reply(r.map_err(EngineError::Failed)),
            None => self.held.lock().expect("lock").push(reply),
        }
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        stream_over(self, call)
    }
}

pub(crate) struct Chat {
    pub(crate) area: ChatArea,
    pub(crate) requests: Requests,
    pub(crate) engine: Fake,
    pub(crate) prefs: Rc<MemPrefs>,
    pub(crate) copied: Vec<String>,
}

pub(crate) fn chat_with(engine: &Fake, prefs: &Rc<MemPrefs>, size: Vec2) -> Harness<'static, Chat> {
    let state = Chat {
        area: ChatArea::default(),
        requests: Requests::default(),
        engine: engine.clone(),
        prefs: Rc::clone(prefs),
        copied: Vec::new(),
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut Chat| {
            let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine)
                .with_prefs(&*s.prefs);
            s.area.composer_ui(ui, &ctx);
            s.area.ui(ui, &ctx);
            ui.ctx().output(|o| {
                s.copied.extend(o.commands.iter().filter_map(|c| match c {
                    OutputCommand::CopyText(t) => Some(t.clone()),
                    _ => None,
                }));
            });
        },
        state,
    );
    h.run();
    h
}

pub(crate) fn chat(engine: &Fake) -> Harness<'static, Chat> {
    chat_with(engine, &Rc::default(), WIDE)
}

pub(crate) fn send(h: &mut Harness<'static, Chat>, prompt: &str) {
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    h.get_by_role(Role::MultilineTextInput).type_text(prompt);
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

pub(crate) fn has(h: &Harness<'static, Chat>, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

pub(crate) fn click(h: &mut Harness<'static, Chat>, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run();
}

pub(crate) fn toasts(h: &Harness<'static, Chat>) -> Vec<(String, String)> {
    h.state()
        .requests
        .take_toasts()
        .into_iter()
        .map(|t: ToastOpts| (t.title, t.desc))
        .collect()
}

pub(crate) fn toast(title: &str, desc: &str) -> Vec<(String, String)> {
    vec![(title.to_owned(), desc.to_owned())]
}

/// A turn whose stream is still open after `lines`.
pub(crate) fn running(lines: &[&str]) -> Fake {
    let mut body = String::from(
        r#"{"type":"turn-snapshot","snapshot":{"turnId":"t1","running":true,"sessionId":"s","pending":[],"text":"","prompt":"p"}}"#,
    );
    for l in lines {
        body.push('\n');
        body.push_str(l);
    }
    Fake::default().on("/api/chat", Ok(&body))
}

#[expect(clippy::fn_params_excessive_bools, reason = "the engine's own flag")]
pub(crate) fn liveness(state: &str, can_stop: bool) -> String {
    format!(
        r#"{{"type":"progress","progress":{{"elapsedMs":4000,"lastSignalMs":1000,"stepsDone":0,"stepsOpen":[],"liveness":{{"state":"{state}","label":"quiet for 5 m","detail":"d","canStopCall":{can_stop}}}}}}}"#
    )
}
