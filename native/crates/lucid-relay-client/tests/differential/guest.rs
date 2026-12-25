// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use std::cell::RefCell;
use std::rc::Rc;

use lucid_relay_client::frames::{AnswerScope, Frame, SttSource};
use lucid_relay_client::guest::{
    CollabGuest, GuestHooks, GuestStartOpts, GuestTransport, GuestView,
};
use lucid_relay_client::support::{CloseHandler, FrameHandler, OpenHandler};
use lucid_relay_client::turn_journal::TranscriptTurn;
use serde_json::{Value, json};

#[derive(Default)]
struct Wire {
    sent: RefCell<Vec<Value>>,
    on_open: RefCell<Option<Rc<OpenHandler>>>,
    on_frame: RefCell<Option<Rc<FrameHandler>>>,
    on_close: RefCell<Option<Rc<CloseHandler>>>,
}

struct Mock(Rc<Wire>);

impl Wire {
    fn open(&self) {
        let sink = self.on_open.borrow().clone().expect("wired");
        sink();
    }
}

impl GuestTransport for Mock {
    fn set_on_open(&self, sink: OpenHandler) {
        *self.0.on_open.borrow_mut() = Some(Rc::new(sink));
    }
    fn set_on_frame(&self, sink: FrameHandler) {
        *self.0.on_frame.borrow_mut() = Some(Rc::new(sink));
    }
    fn set_on_close(&self, sink: CloseHandler) {
        *self.0.on_close.borrow_mut() = Some(Rc::new(sink));
    }
    fn connect(&self) {
        self.0.open();
    }
    fn send(&self, frame: &Frame, _: u32) {
        let mut sent = frame.to_json();
        // The id each write has here.
        assert_eq!(
            sent["wid"].is_string(),
            matches!(frame, Frame::Write { .. }),
            "{sent}"
        );
        sent.as_object_mut().expect("object").remove("wid");
        self.0.sent.borrow_mut().push(sent);
    }
    fn close(&self) {
        self.0.sent.borrow_mut().push(json!("closed"));
    }
}

struct Quiet;
impl GuestHooks for Quiet {}

/// The view as `JSON.stringify` writes it, through the wire encoders.
fn view_json(v: &GuestView) -> Value {
    let turns: Value = v.transcript.iter().map(TranscriptTurn::to_json).collect();
    let phase = format!("{:?}", v.phase).to_lowercase();
    let people: Vec<Value> = v
        .participants
        .iter()
        .map(|p| {
            json!({ "peerId": p.peer_id, "name": p.name,
                    "role": format!("{:?}", p.role).to_lowercase(),
                    "access": format!("{:?}", p.access).to_lowercase() })
        })
        .collect();
    let header = v.header.as_ref().map(|h| {
        json!({ "sessionId": h.session_id, "title": h.title, "model": h.model,
                "hostName": h.host_name, "startedAt": 5 })
    });
    let options = v.options.as_ref().map(|o| {
        let models: Vec<Value> = o
            .models
            .iter()
            .map(|m| json!({ "value": m.value, "name": m.name }))
            .collect();
        let workspaces: Vec<Value> = o
            .workspaces
            .iter()
            .map(|w| json!({ "id": w.id, "name": w.name, "isGit": w.is_git }))
            .collect();
        json!({ "models": models, "activeModel": o.active_model, "workspaces": workspaces,
                "activeWorkspaceId": o.active_workspace_id })
    });
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a whole percentage"
    )]
    let context = v.context_pct.map(|p| p as i64);
    json!({ "phase": phase, "header": header, "transcript": turns, "participants": people,
            "model": v.model, "contextPct": context, "readOnly": v.read_only, "options": options,
            "note": v.note })
}

fn call(guest: &CollabGuest, op: &Value) -> bool {
    let text = |k: &str| op[k].as_str().expect("text");
    let (a, b, flag) = (text("a"), text("b"), op["flag"] == true);
    match text("name") {
        "sendPrompt" => {
            let images = if flag {
                vec!["data:x".to_owned(), String::new()]
            } else {
                Vec::new()
            };
            guest.send_prompt(b, &images, None, flag.then_some(SttSource::Host))
        }
        "watch" => guest.watch(a),
        "abort" => guest.abort(),
        "setModel" => guest.set_model(a),
        "setWorkspace" => guest.set_workspace(a),
        "fleetPrompt" => guest.fleet_prompt(a, b),
        "fleetStop" => guest.fleet_stop(a),
        "fleetAnswer" => guest.fleet_answer(a, b, flag, flag.then_some(AnswerScope::Session)),
        "interject" => guest.interject(a, b),
        other => panic!("unknown call {other}"),
    }
}

pub(super) fn run(cases: &[Value]) {
    for (script, case) in cases.iter().enumerate() {
        let wire = Rc::new(Wire::default());
        let opts = GuestStartOpts {
            name: "n".into(),
            write_token: (case["full"] == true).then(|| vec![7; 16]),
        };
        let guest = CollabGuest::new(Mock(Rc::clone(&wire)), opts, Rc::new(Quiet));
        guest.seed_since(case["seedSince"].as_f64().expect("seed"));
        guest.start();
        assert_eq!(
            Value::Array(wire.sent.take()),
            case["started"],
            "script {script}"
        );
        for (i, op) in case["ops"].as_array().expect("ops").iter().enumerate() {
            let mut result = Value::Null;
            match op["op"].as_str().expect("op") {
                "host" => {
                    if let Some(frame) = Frame::from_json(&op["frame"]) {
                        let sink = wire.on_frame.borrow().clone().expect("wired");
                        sink(frame, 0);
                    }
                }
                "open" => wire.open(),
                "drop" => {
                    let sink = wire.on_close.borrow().clone().expect("wired");
                    sink(op["reason"].as_str().expect("reason"), op["again"] == true);
                }
                "leave" => guest.leave(op["reason"].as_str().expect("reason")),
                _ => result = Value::Bool(call(&guest, op)),
            }
            let posture = guest.posture();
            let got = json!({
                "sent": wire.sent.take(), "result": result, "view": view_json(&guest.view()),
                "since": guest.since(),
                "posture": { "cui": posture.cui, "lockdown": posture.lockdown },
                "watching": guest.watching(),
            });
            assert_eq!(got, case["output"][i], "script {script} op {i}: {op}");
        }
    }
}
