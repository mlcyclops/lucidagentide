// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use lucid_relay_client::crypto::ShareKey;
use lucid_relay_client::fanout_host::RelayControlMessage;
use lucid_relay_client::frames::{
    Access, AnswerScope, Frame, HostFrame, Participant, Posture, SessionHeader, SttSource,
};
use lucid_relay_client::host::{
    CollabHost, GuestPrompt, HostHooks, HostStartOpts, HostTransport, ParticipantChange,
};
use lucid_relay_client::intake::Intake;
use lucid_relay_client::support::{ControlHandler, FrameHandler, OpenHandler};
use lucid_relay_client::turn_journal::TranscriptTurn;
use serde_json::{Value, json};

#[derive(Default)]
struct Wire {
    log: RefCell<Vec<Value>>,
    on_frame: RefCell<Option<Rc<FrameHandler>>>,
    on_control: RefCell<Option<Rc<ControlHandler>>>,
    posture: Cell<Option<Posture>>,
    now: Arc<AtomicI64>,
}

impl Wire {
    fn push(&self, entry: Value) {
        self.log.borrow_mut().push(entry);
    }
}

struct Mock(Rc<Wire>);

impl HostTransport for Mock {
    fn intake(&self) -> Intake {
        let key = ShareKey::generate().expect("rng");
        let now = Arc::clone(&self.0.now);
        Intake::new(key, Arc::new(move || now.load(Ordering::SeqCst)))
    }
    fn set_on_frame(&self, sink: FrameHandler) {
        *self.0.on_frame.borrow_mut() = Some(Rc::new(sink));
    }
    fn set_on_open(&self, _: OpenHandler) {}
    fn set_on_control(&self, sink: ControlHandler) {
        *self.0.on_control.borrow_mut() = Some(Rc::new(sink));
    }
    fn connect(&self) {}
    fn send(&self, frame: &Frame, target_peer: u32) {
        self.0.push(json!(["send", target_peer, frame.to_json()]));
    }
    fn close(&self) {
        self.0.push(json!(["closed"]));
    }
}

fn who(g: &Participant) -> Value {
    let access = if g.access == Access::Edit {
        "edit"
    } else {
        "view"
    };
    json!([g.peer_id, g.name, access])
}

fn lane_turns(lane: &str) -> Vec<TranscriptTurn> {
    if lane != "lane-1" {
        return Vec::new();
    }
    let sync = json!({ "t": "lane-sync", "lane": lane, "transcript": [
        { "role": "user", "text": "task" },
        { "role": "assistant", "text": "did", "thinking": "t", "error": "boom" },
        { "role": "assistant", "text": "wip", "live": true },
    ]});
    match Frame::from_json(&sync) {
        Some(Frame::Host(HostFrame::LaneSync { transcript, .. })) => transcript,
        _ => panic!("lane turns"),
    }
}

struct Hooks(Rc<Wire>);

impl HostHooks for Hooks {
    fn guest_prompt(&self, p: GuestPrompt, g: &Participant) {
        let audio = p.audio.map(|a| json!({ "b64": a.b64, "mime": a.mime }));
        let stt = p.stt_source.map(SttSource::as_str);
        self.0
            .push(json!(["prompt", who(g), p.text, p.images, audio, stt]));
    }
    fn guest_abort(&self, g: &Participant) {
        self.0.push(json!(["abort", who(g)]));
    }
    fn guest_set_model(&self, v: &str, g: &Participant) {
        self.0.push(json!(["model", who(g), v]));
    }
    fn guest_set_workspace(&self, v: &str, g: &Participant) {
        self.0.push(json!(["workspace", who(g), v]));
    }
    fn guest_fleet_prompt(&self, l: &str, t: &str, g: &Participant) {
        self.0.push(json!(["fleet-prompt", who(g), l, t]));
    }
    fn guest_fleet_stop(&self, l: &str, g: &Participant) {
        self.0.push(json!(["fleet-stop", who(g), l]));
    }
    fn guest_fleet_answer(
        &self,
        l: &str,
        ask: &str,
        allow: bool,
        s: Option<AnswerScope>,
        g: &Participant,
    ) -> Option<String> {
        let scope = s.map(|s| match s {
            AnswerScope::Once => "once",
            AnswerScope::Session => "session",
        });
        self.0
            .push(json!(["fleet-answer", who(g), l, ask, allow, scope]));
        (ask == "gone").then(|| "changed".to_owned())
    }
    fn guest_interject(&self, t: &str, x: &str, g: &Participant) {
        self.0.push(json!(["interject", who(g), t, x]));
    }
    fn participant(&self, change: ParticipantChange, g: &Participant) {
        let kind = match change {
            ParticipantChange::Join => "join",
            ParticipantChange::Leave => "leave",
        };
        self.0.push(json!([kind, who(g)]));
    }
    fn posture(&self) -> Option<Posture> {
        self.0.posture.get()
    }
    fn lane_transcript(&self, lane: &str) -> Vec<TranscriptTurn> {
        lane_turns(lane)
    }
}

fn options(v: &Value) -> Option<lucid_relay_client::frames::CollabOptions> {
    match Frame::from_json(&json!({ "t": "options", "options": v })) {
        Some(Frame::Host(HostFrame::Options(o))) => Some(o),
        _ => None,
    }
}

fn posture(v: &Value) -> Option<Posture> {
    v.is_object().then(|| Posture {
        cui: v["cui"] == true,
        lockdown: v["lockdown"] == true,
    })
}

/// A number that has not joined gets a text of its own, and a `rejoin`.
fn ask_to_join(output: &mut Value) {
    const VIEWER: &str = "you are watching read-only - the host shared a view link";
    let log = output.as_array_mut().expect("log");
    let refusal = log
        .iter()
        .position(|e| e[0] == "send" && e[2]["message"] == VIEWER);
    if let Some(at) = refusal {
        log[at][2]["message"] = json!(
            "the host does not know you on this connection: you are read-only until you join again"
        );
        let peer = log[at][1].clone();
        log.insert(at + 1, json!(["send", peer, { "t": "rejoin" }]));
    }
}

pub(super) fn run(cases: &[Value]) {
    for (script, case) in cases.iter().enumerate() {
        let wire = Rc::new(Wire::default());
        let mut opts = HostStartOpts::new(SessionHeader {
            session_id: "s".into(),
            title: "t".into(),
            model: "m1".into(),
            host_name: case["hostName"].as_str().expect("name").into(),
            started_at: 1_000.0,
        });
        opts.write_token = Some(vec![7; 16]);
        opts.allow_guest_write = case["write"] == true;
        opts.transcript_limit = case["limit"].as_u64().and_then(|n| usize::try_from(n).ok());
        opts.options = options(&case["options"]);
        opts.hooks = Rc::new(Hooks(Rc::clone(&wire)));
        let host = CollabHost::new(Mock(Rc::clone(&wire)), opts);
        host.start();
        for (i, op) in case["ops"].as_array().expect("ops").iter().enumerate() {
            wire.log.borrow_mut().clear();
            // Time moves on every op, so the rate limit never engages.
            wire.now.fetch_add(10_000, Ordering::SeqCst);
            let peer = || u32::try_from(op["peer"].as_u64().expect("peer")).expect("u32");
            let mut want = case["output"][i].clone();
            if op["op"] == "guest" && !host.participants().iter().any(|p| p.peer_id == peer()) {
                ask_to_join(&mut want);
            }
            match op["op"].as_str().expect("op") {
                "userTurn" => {
                    host.push_user_turn(op["text"].as_str().expect("text"), op["from"].as_str());
                }
                "event" => host.push_event(&op["event"], op["lane"].as_str()),
                "guest" => {
                    if let Some(frame) = Frame::from_json(&op["frame"]) {
                        let sink = wire.on_frame.borrow().clone().expect("started");
                        sink(frame, peer());
                    }
                }
                "left" => {
                    let sink = wire.on_control.borrow().clone().expect("started");
                    sink(RelayControlMessage::PeerLeft { peer: peer() });
                }
                "options" => host.set_options(options(&op["options"])),
                "posture" => wire.posture.set(posture(&op["value"])),
                "stop" => host.stop(op["reason"].as_str().expect("reason")),
                other => panic!("unknown op {other}"),
            }
            wire.push(json!([
                "count",
                host.participant_count(),
                host.lane_watched("lane-1")
            ]));
            let got = Value::Array(wire.log.borrow().clone());
            assert_eq!(got, want, "script {script} op {i}: {op}");
        }
    }
}
