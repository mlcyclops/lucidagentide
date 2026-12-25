// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Runs `diff/share_cases.json`, the cases both ends of a share agree on, twice: over the bare relay socket and
//! over the coordinators with a pipe to each peer.

#[expect(
    dead_code,
    reason = "ts_relay_client uses the rest of the socket double"
)]
mod common;
#[expect(dead_code, reason = "ts_relay_client changes the policy")]
mod hosting;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use base64::Engine as _;
use common::{ManualClock, MockWs, Sockets, factory, new_key, unseal};
use hosting::host_url;
use lucid_relay_client::crypto::{RoomKey, ShareKey, pack_envelope, seal, unpack_envelope};
use lucid_relay_client::frames::{
    Access, AnswerScope, Frame, GuestFrame, HostFrame, MAX_WID_LENGTH, Participant, SessionHeader,
};
use lucid_relay_client::guest::{
    CollabGuest, GuestHooks, GuestStartOpts, HELLO_AGAIN_MS, WRITE_AGAIN_WITHIN_MS,
};
use lucid_relay_client::host::{CollabHost, GuestPrompt, HostHooks, HostStartOpts};
use lucid_relay_client::intake::{
    EDITOR_BYTES, EDITOR_FRAMES, FIRST_FRAME_BYTES, FIRST_FRAMES, GUEST_BYTES, GUEST_FRAMES,
    MAX_FAILED_FRAMES, MAX_NUMBERS, MAX_SEEN_MESSAGES, PeerSeal, REPLAY_FRAMES, Rate, SHARED_BYTES,
    SHARED_FRAMES,
};
use lucid_relay_client::prefer_p2p::P2PInner;
use lucid_relay_client::relay_client::{
    CollabSocket, CollabSocketOptions, HOST_RETURN_MS, MAX_BYTES_PER_PUMP, MAX_CONTROL_BYTES,
    MAX_EARLY_CONTROLS, MAX_ENVELOPE_BYTES, MAX_EVENTS_PER_PUMP,
};
use lucid_relay_client::relay_policy::{RelayPolicy, RelayUrl};
use lucid_relay_client::signaling::SignalMessage;
use lucid_relay_client::support::{CloseHandler, FrameHandler, OpenHandler};
use lucid_relay_client::webrtc_coordinator::{
    PeerFactory, PeerSetup, WebRtcGuestCoordinator, WebRtcHostCoordinator, WebRtcPeer,
    webrtc_guest_coordinator, webrtc_host_coordinator,
};
use serde_json::{Value, json};

const TOKEN: [u8; 16] = [9; 16];

fn doc() -> Value {
    let text = include_str!("../diff/share_cases.json");
    let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(TOKEN);
    serde_json::from_str(&text.replace("$TOKEN", &token)).expect("json")
}

#[derive(Default)]
struct App {
    prompts: RefCell<Vec<String>>,
    answers: RefCell<usize>,
    stops: Cell<usize>,
    lane_stops: Cell<usize>,
    limit_told: Cell<usize>,
    /// The guest's side: refusals its user saw.
    shown: Cell<usize>,
}

fn bump(count: &Cell<usize>) {
    count.set(count.get() + 1);
}

impl HostHooks for App {
    fn guest_prompt(&self, prompt: GuestPrompt, _: &Participant) {
        self.prompts.borrow_mut().push(prompt.text);
    }
    fn guest_fleet_answer(
        &self,
        _: &str,
        _: &str,
        _: bool,
        _: Option<AnswerScope>,
        _: &Participant,
    ) -> Option<String> {
        *self.answers.borrow_mut() += 1;
        None
    }
    fn guest_abort(&self, _: &Participant) {
        bump(&self.stops);
    }
    fn guest_fleet_stop(&self, _: &str, _: &Participant) {
        bump(&self.lane_stops);
    }
    fn message_limit_reached(&self) {
        bump(&self.limit_told);
    }
}

impl GuestHooks for App {
    fn error(&self, _: &str) {
        bump(&self.shown);
    }
}

/// A direct channel that never opens on its own; messages are handed to it.
struct Direct {
    peer: u32,
    seal: PeerSeal,
    on_frame: RefCell<Option<Rc<FrameHandler>>>,
}

impl Direct {
    fn receive(&self, sealed: &[u8]) {
        if let Ok(Some(frame)) = self.seal.open(sealed) {
            let sink = self.on_frame.borrow().clone().expect("wired");
            sink(frame, 0);
        }
    }
}

impl P2PInner for Direct {
    fn set_on_open(&self, _: OpenHandler) {}
    fn set_on_frame(&self, sink: FrameHandler) {
        *self.on_frame.borrow_mut() = Some(Rc::new(sink));
    }
    fn set_on_close(&self, _: CloseHandler) {}
    fn connect(&self) {}
    fn send(&self, _: &Frame, _: u32) {}
    fn close(&self) {}
}

impl WebRtcPeer for Direct {
    fn deliver_signal(&self, _: SignalMessage) {}
}

type Channels = Rc<RefCell<Vec<Rc<Direct>>>>;

fn channels(all: &Channels) -> PeerFactory {
    let all = Rc::clone(all);
    Rc::new(move |setup: PeerSetup| {
        let channel = Rc::new(Direct {
            peer: setup.peer,
            seal: setup.seal,
            on_frame: RefCell::new(None),
        });
        all.borrow_mut().push(Rc::clone(&channel));
        let channel: Rc<dyn WebRtcPeer> = channel;
        channel
    })
}

fn set<K>(opts: &mut CollabSocketOptions<K>, case: &Value, clock: &ManualClock) {
    opts.clock = Some(clock.clock());
    // No wait before a retry.
    opts.jitter = Some(Box::new(|| -1.5));
    opts.max_connection_ms = Some(0);
    opts.max_seen = case["maxSeen"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok());
    if case["gated"] == true {
        opts.auth_token = Some(Box::new(|| Some("id-token".to_owned())));
    }
}

enum End {
    Host(CollabSocket, CollabHost),
    HostPipes(WebRtcHostCoordinator),
    Guest(CollabSocket, CollabGuest),
    GuestPipe(WebRtcGuestCoordinator),
}

struct Rig {
    end: End,
    app: Rc<App>,
    sockets: Sockets,
    channels: Channels,
    clock: ManualClock,
    key: RoomKey,
    raw_key: [u8; 32],
    gated: bool,
    sealed: HashMap<String, Vec<u8>>,
}

impl Rig {
    #[expect(clippy::fn_params_excessive_bools, reason = "a case, run either way")]
    fn new(case: &Value, pipes: bool) -> Self {
        let share_key = ShareKey::generate().expect("rng");
        let raw_key = *share_key.link_bytes();
        let key = RoomKey::import(&raw_key).expect("key");
        let sockets = Sockets::default();
        let clock = ManualClock::new();
        let direct = Channels::default();
        let app = Rc::new(App::default());
        let gated = case["gated"] == true;
        let url = RelayUrl::authorize("wss://r.test/r/x", &RelayPolicy::Open).expect("open");
        let end = if case["role"] == "guest" {
            let mut opts = CollabSocketOptions::new(url, key.clone(), factory(&sockets));
            set(&mut opts, case, &clock);
            let join = GuestStartOpts {
                name: "g".into(),
                write_token: Some(TOKEN.to_vec()),
            };
            let guest_hooks: Rc<dyn GuestHooks> = Rc::<App>::clone(&app);
            if pipes {
                End::GuestPipe(webrtc_guest_coordinator(
                    opts,
                    &channels(&direct),
                    join,
                    guest_hooks,
                ))
            } else {
                let socket = CollabSocket::new(opts);
                let guest = CollabGuest::new(socket.clone(), join, guest_hooks);
                guest.start();
                End::Guest(socket, guest)
            }
        } else {
            let mut opts = CollabSocketOptions::new(
                host_url("wss://r.test", "x").0,
                share_key,
                factory(&sockets),
            );
            set(&mut opts, case, &clock);
            let mut share = HostStartOpts::new(SessionHeader {
                session_id: "s".into(),
                title: "t".into(),
                model: "m".into(),
                host_name: "h".into(),
                started_at: 1.0,
            });
            share.write_token = Some(TOKEN.to_vec());
            share.allow_guest_write = true;
            let hooks: Rc<dyn HostHooks> = Rc::<App>::clone(&app);
            share.hooks = hooks;
            if pipes {
                End::HostPipes(webrtc_host_coordinator(opts, channels(&direct), share))
            } else {
                let socket = CollabSocket::new(opts);
                let host = CollabHost::new(socket.clone(), share);
                host.start();
                End::Host(socket, host)
            }
        };
        Self {
            end,
            app,
            sockets,
            channels: direct,
            clock,
            key,
            raw_key,
            gated,
            sealed: HashMap::new(),
        }
    }

    fn socket(&self) -> &CollabSocket {
        match &self.end {
            End::Host(socket, _) | End::Guest(socket, _) => socket,
            End::HostPipes(c) => &c.socket,
            End::GuestPipe(c) => &c.socket,
        }
    }
    fn host(&self) -> &CollabHost {
        match &self.end {
            End::Host(_, host) => host,
            End::HostPipes(c) => &c.host,
            _ => panic!("a guest case"),
        }
    }
    fn guest(&self) -> &CollabGuest {
        match &self.end {
            End::Guest(_, guest) => guest,
            End::GuestPipe(c) => &c.guest,
            _ => panic!("a host case"),
        }
    }
    fn pump(&self) {
        // Often enough for the largest script: a call takes at most 256 messages.
        for _ in 0..4 {
            match &self.end {
                End::Host(socket, _) | End::Guest(socket, _) => socket.pump(),
                End::HostPipes(c) => c.pump(),
                End::GuestPipe(c) => c.pump(),
            }
        }
    }
    fn ws(&self, back: usize) -> Rc<MockWs> {
        let all = self.sockets.borrow();
        Rc::clone(&all[all.len() - 1 - back])
    }

    fn arrive(&self, step: &Value, sealed: &[u8]) {
        let peer = number(&step["peer"]);
        if step["via"] == "direct" {
            let channel = self
                .channels
                .borrow()
                .iter()
                .rev()
                .filter(|c| c.peer == peer)
                .nth(usize::from(step["on"] == "old"))
                .cloned();
            channel.expect("a pipe to this number").receive(sealed);
        } else {
            self.ws(usize::from(step["on"] == "old"))
                .emit_binary(pack_envelope(peer, sealed));
        }
    }

    /// Every frame sent on the sockets from the `skip`th on, with its target.
    fn sent(&self, skip: usize) -> Vec<(Frame, u32)> {
        let mut out = Vec::new();
        for ws in self.sockets.borrow().iter().skip(skip) {
            for wire in ws.binaries.borrow().iter() {
                let (peer, _) = unpack_envelope(wire).expect("envelope");
                out.push((unseal(&self.key, wire), peer));
            }
        }
        out
    }

    /// Every write the guest sent: kind and text, and its id.
    fn writes(&self) -> Vec<(String, String)> {
        let sent = self.sent(0).into_iter().filter_map(|(f, _)| match f {
            Frame::Write { wid, frame } => {
                let shown = match &frame {
                    GuestFrame::Prompt { text, .. } | GuestFrame::Interject { text, .. } => {
                        format!("{} {text}", frame.kind())
                    }
                    _ => frame.kind().to_owned(),
                };
                Some((shown, wid))
            }
            _ => None,
        });
        sent.collect()
    }

    fn write(&self, write: &Value) {
        let guest = self.guest();
        let text = |key: &str| write[key].as_str().expect("text");
        let sent = match text("t") {
            "prompt" => guest.send_prompt(text("text"), &[], None, None),
            "abort" => guest.abort(),
            "fleet-stop" => guest.fleet_stop(text("laneId")),
            "fleet-answer" => {
                guest.fleet_answer(text("laneId"), "", true, Some(AnswerScope::Session))
            }
            "interject" => guest.interject(text("target"), text("text")),
            other => panic!("unknown write {other}"),
        };
        assert!(sent, "{write}");
    }

    fn step(&mut self, step: &Value) {
        let times = step["times"].as_u64().unwrap_or(1);
        let pad = "x".repeat(usize::try_from(step["pad"].as_u64().unwrap_or(0)).expect("small"));
        match step["do"].as_str().expect("do") {
            "open" => {
                let ws = self.ws(0);
                ws.open();
                self.pump();
                for message in step["before"].as_array().into_iter().flatten() {
                    ws.emit_text(&message.to_string());
                }
                if self.gated {
                    ws.emit_text(r#"{"t":"auth-ok"}"#);
                }
            }
            "drop" => self.ws(0).emit_close(1006, ""),
            "close" => {
                let code = step["code"].as_u64().expect("code");
                self.ws(0)
                    .emit_close(u16::try_from(code).expect("small"), "");
            }
            "write" => self.write(&step["write"]),
            "corrupt" => {
                let mut sealed = self.sealed[step["id"].as_str().expect("id")].clone();
                *sealed.last_mut().expect("sealed") ^= 1;
                self.arrive(step, &sealed);
            }
            "rotate" => self.socket().resume(30_000),
            "wait" => self.clock.advance(step["ms"].as_i64().expect("ms")),
            "control" => self.ws(0).emit_text(&step["message"].to_string()),
            "frame" => {
                let mut frame = step["frame"].clone();
                if !pad.is_empty() {
                    frame["text"] = pad.into();
                }
                let named = frame["wid"].as_str().and_then(|w| w.strip_prefix("$WID"));
                if let Some(nth) = named {
                    let nth: usize = nth.parse().expect("number");
                    frame["wid"] = self.writes()[nth - 1].1.clone().into();
                }
                let frame = Frame::from_json(&frame).expect("a known frame");
                for _ in 0..times {
                    let sealed = seal(&self.key, &frame).expect("seal");
                    if step["hold"] != true {
                        self.arrive(step, &sealed);
                    }
                    if let Some(id) = step["id"].as_str() {
                        self.sealed.insert(id.to_owned(), sealed);
                    }
                }
            }
            "again" => {
                let sealed = self.sealed[step["id"].as_str().expect("id")].clone();
                for _ in 0..times {
                    self.arrive(step, &sealed);
                }
            }
            "foreign" => {
                let frame = common::error_frame(&pad);
                for _ in 0..times {
                    let sealed = seal(&new_key(), &frame).expect("seal");
                    self.arrive(step, &sealed);
                }
            }
            "notJson" => {
                for _ in 0..times {
                    self.arrive(step, &common::seal_text(&self.raw_key, "not json"));
                }
            }
            "expect" => self.expect(step),
            other => panic!("unknown step {other}"),
        }
        self.pump();
    }

    fn expect(&self, step: &Value) {
        for (what, want) in step.as_object().expect("object") {
            let last = self.sockets.borrow().len() - 1;
            let count = |kind: &str| {
                let sent = self.sent(last);
                json!(sent.iter().filter(|(f, _)| f.kind() == kind).count())
            };
            let errors = || {
                let errors = self.sent(0).into_iter().filter_map(|(f, peer)| match f {
                    Frame::Host(HostFrame::Error { message, wid }) => Some((peer, message, wid)),
                    _ => None,
                });
                errors.collect::<Vec<_>>()
            };
            let got = match what.as_str() {
                "do" => continue,
                "errors" => {
                    let sent = errors();
                    for error in want.as_array().expect("list") {
                        let (peer, part) = (number(&error[0]), error[1].as_str().expect("text"));
                        assert!(
                            sent.iter().any(|(p, m, _)| *p == peer && m.contains(part)),
                            "{error} not in {sent:?}"
                        );
                    }
                    assert_eq!(want == &json!([]), sent.is_empty(), "{sent:?}");
                    continue;
                }
                "errorCount" => json!(errors().len()),
                "refusedWids" => errors().into_iter().filter_map(|e| e.2).collect(),
                "stops" => json!(self.app.stops.get()),
                "laneStops" => json!(self.app.lane_stops.get()),
                "limitTold" => json!(self.app.limit_told.get()),
                "shown" => json!(self.app.shown.get()),
                "writes" => self.writes().into_iter().map(|w| w.0).collect(),
                "prompts" => json!(*self.app.prompts.borrow()),
                "promptCount" => json!(self.app.prompts.borrow().len()),
                "answers" => json!(*self.app.answers.borrow()),
                "guests" => self
                    .host()
                    .participants()
                    .iter()
                    .map(|p| {
                        json!([
                            p.peer_id,
                            if p.access == Access::Edit {
                                "edit"
                            } else {
                                "view"
                            }
                        ])
                    })
                    .collect(),
                "watched" => json!(self.host().lane_watched("l")),
                "pipes" => match &self.end {
                    End::HostPipes(c) => json!(c.fanout.guest_count()),
                    _ => continue,
                },
                "closed" => json!(self.socket().is_closed()),
                "dials" => json!(last + 1),
                "posture" => {
                    let p = self.guest().posture();
                    json!({ "cui": p.cui, "lockdown": p.lockdown })
                }
                "rejoins" => count("rejoin"),
                "hellos" => count("hello"),
                "welcomes" => count("welcome"),
                "lastHello" => {
                    let hello = self
                        .sent(last)
                        .into_iter()
                        .rfind(|(f, _)| f.kind() == "hello");
                    hello.expect("a hello").0.to_json()
                }
                other => panic!("unknown expectation {other}"),
            };
            assert_eq!(&got, want, "{what}");
        }
    }
}

fn number(v: &Value) -> u32 {
    u32::try_from(v.as_u64().expect("number")).expect("u32")
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "every case, run either way"
)]
fn run(pipes: bool) {
    let doc = doc();
    let mut ran = 0;
    for case in doc["cases"].as_array().expect("cases") {
        if case["direct"] == true && !pipes {
            continue;
        }
        let name = case["name"].as_str().expect("name");
        let mut rig = Rig::new(case, pipes);
        for (i, step) in case["steps"].as_array().expect("steps").iter().enumerate() {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rig.step(step)));
            assert!(result.is_ok(), "case {name:?}, step {i}: {step}");
        }
        ran += 1;
    }
    assert!(ran > 15, "{ran} cases");
}

#[test]
fn the_share_cases_hold_over_the_relay_socket() {
    run(false);
}

#[test]
fn the_share_cases_hold_over_the_coordinators() {
    run(true);
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "every limit is a small whole number"
)]
fn whole(n: f64) -> i64 {
    n as i64
}

fn limits(frames: Rate, bytes: Rate) -> Value {
    json!({
        "frames": whole(frames.burst),
        "framesPerSecond": whole(frames.per_second),
        "bytes": whole(bytes.burst),
        "bytesPerSecond": whole(bytes.per_second),
    })
}

#[test]
fn the_bounds_in_the_file_are_the_ones_in_use() {
    let used = json!({
        "seenMessages": MAX_SEEN_MESSAGES,
        "refusedSeenMessages": MAX_SEEN_MESSAGES / 2,
        "seenIvBytes": 12,
        "failedFramesUntilLeft": MAX_FAILED_FRAMES,
        "numbers": MAX_NUMBERS,
        "controlMessagesBeforeAuthOk": MAX_EARLY_CONTROLS,
        "controlMessageBytes": MAX_CONTROL_BYTES,
        "envelopeBytes": MAX_ENVELOPE_BYTES,
        "newOrViewing": limits(GUEST_FRAMES, GUEST_BYTES),
        "editing": limits(EDITOR_FRAMES, EDITOR_BYTES),
        "shared": limits(SHARED_FRAMES, SHARED_BYTES),
        "helloOrWatchCosts": whole(REPLAY_FRAMES),
        "bytesPerPump": MAX_BYTES_PER_PUMP,
        "eventsPerPump": MAX_EVENTS_PER_PUMP,
        "firstFrame": {
            "maxBytes": FIRST_FRAME_BYTES,
            "frames": whole(FIRST_FRAMES.burst),
            "framesPerSecond": whole(FIRST_FRAMES.per_second),
        },
        "helloAgainMs": HELLO_AGAIN_MS,
        "widLength": MAX_WID_LENGTH,
        "writeAgainWithinMs": WRITE_AGAIN_WITHIN_MS,
        "hostReturnMs": HOST_RETURN_MS,
    });
    assert_eq!(doc()["bounds"], used);
}
