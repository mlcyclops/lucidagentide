// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One Rust end and one TypeScript end of a share, both directions, over the in-memory relay. The TS end is
//! `diff/interop_peer.ts` under `bun` (on PATH, as in CI), with its socket bridged over stdio.

#[expect(dead_code, reason = "ts_relay_client changes the policy")]
mod hosting;
mod memory_relay;

use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, sync_channel};
use std::time::{Duration, Instant};

use base64::Engine as _;
use hosting::host_url;
use lucid_relay_client::crypto::{RoomKey, ShareKey, generate_room_key, generate_write_token};
use lucid_relay_client::frames::{Frame, HostFrame, Participant, Posture, SessionHeader, Welcome};
use lucid_relay_client::guest::{CollabGuest, GuestHooks, GuestPhase, GuestStartOpts};
use lucid_relay_client::host::{CollabHost, GuestPrompt, HostHooks, HostStartOpts};
use lucid_relay_client::relay_client::{CollabSocket, CollabSocketOptions, SocketEvent, WebSocket};
use lucid_relay_client::relay_policy::{RelayPolicy, RelayUrl};
use memory_relay::MemoryRelay;
use serde_json::{Value, json};

const MAX_LINE: u64 = 4 * 1024 * 1024;
const DEADLINE: Duration = Duration::from_secs(30);
/// Text a TS `JSON.stringify` and this reader must agree on: astral, control and line separator characters.
const WORDS: &str = "h\u{e9} \u{1f980} \u{2028} \t \"quoted\" \\ end";

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// The TS end: a child process and its seat in the relay.
struct Ts {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    seat: Rc<dyn WebSocket>,
    reports: Vec<Value>,
}

impl Drop for Ts {
    fn drop(&mut self) {
        // Ours alone; it may already have exited.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Ts {
    fn spawn(relay: &MemoryRelay, role: &str, key: &[u8], token: &[u8]) -> Self {
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/diff/interop_peer.ts");
        let mut child = Command::new("bun")
            .args(["--no-install", script, role, &b64(key), &b64(token)])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("bun on PATH runs the TypeScript end");
        let stdin = child.stdin.take().expect("piped");
        let stdout = child.stdout.take().expect("piped");
        let (send, lines) = sync_channel(64);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = String::new();
                match (&mut reader).take(MAX_LINE).read_line(&mut line) {
                    Ok(n) if n > 0 && line.ends_with('\n') => {
                        if send.send(line).is_err() {
                            break;
                        }
                    }
                    _ => break,
                }
            }
        });
        let seat = (relay.factory())(&format!("ws://interop/r/room?role={role}"));
        Self {
            child,
            stdin,
            lines,
            seat,
            reports: Vec::new(),
        }
    }

    fn write(&mut self, line: &Value) {
        writeln!(self.stdin, "{line}").expect("the TS end is running");
    }

    /// Moves traffic both ways once.
    fn pump(&mut self) {
        while let Some(event) = self.seat.poll() {
            match event {
                SocketEvent::Open => self.write(&json!({ "open": true })),
                SocketEvent::Text(s) => self.write(&json!({ "s": s })),
                SocketEvent::Binary(b) => self.write(&json!({ "b": b64(&b) })),
                SocketEvent::Close { code: 1006, .. } => self.write(&json!({ "cut": 1006 })),
                // Not forwarded, so the TS end reads the `bye` sent just before it.
                SocketEvent::Close { .. } => {}
            }
        }
        while let Ok(line) = self.lines.recv_timeout(Duration::from_millis(5)) {
            let v: Value = serde_json::from_str(&line).expect("a JSON line");
            if let Some(b) = v["b"].as_str() {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(b)
                    .expect("base64");
                self.seat.send_binary(&bytes).expect("seated");
            } else if let Some(s) = v["s"].as_str() {
                self.seat.send_text(s).expect("seated");
            } else {
                self.reports.push(v);
            }
        }
    }

    fn report(&self, ev: &str) -> Option<&Value> {
        self.reports.iter().find(|r| r["ev"] == ev)
    }

    fn reports(&self, ev: &str) -> usize {
        self.reports.iter().filter(|r| r["ev"] == ev).count()
    }

    fn redial(&mut self, relay: &MemoryRelay, role: &str) {
        self.seat = (relay.factory())(&format!("ws://interop/r/room?role={role}"));
    }
}

fn run_until(ts: &mut Ts, socket: &CollabSocket, what: &str, done: impl Fn(&Ts) -> bool) {
    let start = Instant::now();
    while !done(ts) {
        assert!(start.elapsed() < DEADLINE, "timed out waiting for {what}");
        ts.pump();
        socket.pump();
    }
}

fn socket(relay: &MemoryRelay, key: RoomKey) -> CollabSocket {
    let url = RelayUrl::authorize("ws://interop/r/room", &RelayPolicy::Open).expect("open");
    CollabSocket::new(CollabSocketOptions::new(url, key, relay.factory()))
}

fn hosting_socket(relay: &MemoryRelay, key: ShareKey) -> CollabSocket {
    let (url, _) = host_url("ws://interop", "room");
    CollabSocket::new(CollabSocketOptions::new(url, key, relay.factory()))
}

fn writing_host(app: &Rc<App>, token: &[u8]) -> HostStartOpts {
    let mut opts = HostStartOpts::new(SessionHeader {
        session_id: "rs-session".into(),
        title: WORDS.into(),
        model: "model-a".into(),
        host_name: "rusty".into(),
        started_at: 1_000.0,
    });
    opts.write_token = Some(token.to_vec());
    opts.allow_guest_write = true;
    let hooks: Rc<dyn HostHooks> = Rc::<App>::clone(app);
    opts.hooks = hooks;
    opts
}

#[derive(Default)]
struct App {
    prompts: RefCell<Vec<(String, String)>>,
    notes: RefCell<Vec<String>>,
    welcomes: RefCell<Vec<Welcome>>,
    events: RefCell<Vec<(Value, Option<u64>)>>,
    turns: RefCell<Vec<String>>,
}

impl HostHooks for App {
    fn guest_prompt(&self, prompt: GuestPrompt, guest: &Participant) {
        self.prompts
            .borrow_mut()
            .push((prompt.text, guest.name.clone()));
    }
    fn guest_interject(&self, _: &str, text: &str, _: &Participant) {
        self.notes.borrow_mut().push(text.to_owned());
    }
    fn posture(&self) -> Option<Posture> {
        Some(Posture {
            cui: false,
            lockdown: true,
        })
    }
}

impl GuestHooks for App {
    fn welcome(&self, welcome: &Welcome) {
        self.welcomes.borrow_mut().push(welcome.clone());
    }
    fn event(&self, event: &Value, seq: Option<u64>) {
        self.events.borrow_mut().push((event.clone(), seq));
    }
    fn user_turn(&self, text: &str, _: &str, _: Option<u64>) {
        self.turns.borrow_mut().push(text.to_owned());
    }
}

fn tool_event() -> Value {
    json!({ "type": "tool", "id": "c1", "name": "edit", "detail": WORDS,
            "code": { "path": "a.ts", "oldText": "a\n", "newText": "b\n" } })
}

#[test]
fn a_rust_host_serves_a_typescript_guest() {
    let relay = MemoryRelay::new();
    let share = ShareKey::generate().expect("rng");
    let key = *share.link_bytes();
    let token = generate_write_token().expect("rng");
    let app = Rc::new(App::default());
    let host_socket = hosting_socket(&relay, share);
    let host = CollabHost::new(host_socket.clone(), writing_host(&app, &token));
    host.start();
    host.push_user_turn("earlier", None);
    host.push_event(&tool_event(), None);
    host.push_event(&json!({ "type": "done", "text": WORDS }), None);
    host_socket.pump();

    let mut ts = Ts::spawn(&relay, "guest", &key, &token);
    run_until(&mut ts, &host_socket, "the welcome", |ts| {
        ts.report("welcome").is_some()
    });
    let welcome = ts.report("welcome").expect("welcome");
    assert_eq!(welcome["header"]["title"], WORDS);
    assert_eq!(welcome["header"]["startedAt"], 1000);
    assert_eq!(welcome["readOnly"], false);
    assert_eq!(
        welcome["posture"],
        json!({ "cui": false, "lockdown": true })
    );
    assert_eq!(welcome["transcript"][0]["text"], "earlier");
    assert_eq!(welcome["transcript"][1]["text"], WORDS);
    assert_eq!(welcome["transcript"][1]["tools"][0]["add"], 1);

    // A guest that does not know this frame goes on as before.
    host_socket.send(&Frame::Host(HostFrame::Rejoin), 0);
    ts.write(&json!({ "cmd": "prompt", "text": WORDS }));
    ts.write(&json!({ "cmd": "interject", "text": "steer" }));
    run_until(&mut ts, &host_socket, "the prompt and note", |_| {
        !app.notes.borrow().is_empty()
    });
    assert_eq!(
        *app.prompts.borrow(),
        [(WORDS.to_owned(), "tess".to_owned())]
    );
    assert_eq!(*app.notes.borrow(), ["steer"]);

    host.push_user_turn("next", Some("tess"));
    host.push_event(&json!({ "type": "token", "text": "live" }), None);
    host.stop("over");
    run_until(&mut ts, &host_socket, "the end", |ts| {
        ts.report("end").is_some()
    });
    assert_eq!(ts.report("userTurn").expect("turn")["seq"], 3);
    assert_eq!(ts.report("event").expect("event")["event"]["text"], "live");
    assert_eq!(ts.report("event").expect("event")["seq"], 4);
    assert_eq!(ts.report("end").expect("end")["reason"], "over");
}

#[test]
fn a_typescript_host_serves_a_rust_guest() {
    let relay = MemoryRelay::new();
    let key = generate_room_key().expect("rng");
    let token = generate_write_token().expect("rng");
    let mut ts = Ts::spawn(&relay, "host", &key, &token);
    let app = Rc::new(App::default());
    let guest_socket = socket(&relay, RoomKey::import(&key).expect("key"));
    ts.write(&json!({ "cmd": "userTurn", "text": WORDS }));
    ts.write(&json!({ "cmd": "event", "event": tool_event() }));
    ts.write(&json!({ "cmd": "event", "event": { "type": "done", "text": "done" } }));

    let hooks: Rc<dyn GuestHooks> = Rc::<App>::clone(&app);
    let guest = CollabGuest::new(
        guest_socket.clone(),
        GuestStartOpts {
            name: "rusty".into(),
            write_token: Some(token.to_vec()),
        },
        hooks,
    );
    guest.start();
    run_until(&mut ts, &guest_socket, "the welcome", |_| {
        !app.welcomes.borrow().is_empty()
    });
    let welcome = app.welcomes.borrow()[0].clone();
    assert_eq!(welcome.header.session_id, "ts-session");
    assert!(!welcome.read_only);
    assert_eq!(
        guest.posture(),
        Posture {
            cui: false,
            lockdown: true
        }
    );
    assert_eq!(welcome.transcript[0].text, WORDS);
    let tools = welcome.transcript[1].tools.as_ref().expect("tools");
    assert_eq!((tools[0].detail.as_str(), tools[0].add), (WORDS, Some(1)));
    assert_eq!(guest.since(), 2);

    assert!(guest.send_prompt(WORDS, &[], None, None));
    assert!(guest.interject("master", "steer"));
    run_until(&mut ts, &guest_socket, "the prompt and note", |ts| {
        ts.report("interject").is_some()
    });
    assert_eq!(ts.report("prompt").expect("prompt")["text"], WORDS);
    assert_eq!(ts.report("prompt").expect("prompt")["from"], "rusty");

    ts.write(&json!({ "cmd": "userTurn", "text": "next" }));
    ts.write(&json!({ "cmd": "event", "event": { "type": "token", "text": "live" } }));
    ts.write(&json!({ "cmd": "stop", "reason": "over" }));
    run_until(&mut ts, &guest_socket, "the end", |_| {
        guest.view().phase == GuestPhase::Ended
    });
    // The first turn was also broadcast live, the guest being seated before its hello.
    assert_eq!(*app.turns.borrow(), [WORDS, "next"]);
    let last = app.events.borrow().last().cloned();
    assert_eq!(
        last,
        Some((json!({ "type": "token", "text": "live" }), Some(4)))
    );
    assert_eq!(guest.view().note.as_deref(), Some("over"));
}

#[test]
fn a_typescript_guest_that_reconnects_writes_to_a_rust_host_again() {
    let relay = MemoryRelay::new();
    let share = ShareKey::generate().expect("rng");
    let key = *share.link_bytes();
    let token = generate_write_token().expect("rng");
    let app = Rc::new(App::default());
    let host_socket = hosting_socket(&relay, share);
    let host = CollabHost::new(host_socket.clone(), writing_host(&app, &token));
    host.start();
    host_socket.pump();
    let mut ts = Ts::spawn(&relay, "guest", &key, &token);
    run_until(&mut ts, &host_socket, "the welcome", |ts| {
        ts.reports("welcome") == 1
    });
    relay.cut_guests();
    run_until(&mut ts, &host_socket, "the new dial", |ts| {
        ts.reports("dial") == 1
    });
    ts.redial(&relay, "guest");
    run_until(&mut ts, &host_socket, "the second welcome", |ts| {
        ts.reports("welcome") == 2
    });
    ts.write(&json!({ "cmd": "prompt", "text": WORDS }));
    run_until(&mut ts, &host_socket, "the prompt", |_| {
        !app.prompts.borrow().is_empty()
    });
    assert_eq!(host.participant_count(), 1);
}

#[test]
fn a_rust_guest_writes_to_a_typescript_host_after_either_reconnects() {
    let relay = MemoryRelay::new();
    let key = generate_room_key().expect("rng");
    let token = generate_write_token().expect("rng");
    let mut ts = Ts::spawn(&relay, "host", &key, &token);
    let app = Rc::new(App::default());
    let guest_socket = socket(&relay, RoomKey::import(&key).expect("key"));
    let hooks: Rc<dyn GuestHooks> = Rc::<App>::clone(&app);
    let opts = GuestStartOpts {
        name: "rusty".into(),
        write_token: Some(token.to_vec()),
    };
    let guest = CollabGuest::new(guest_socket.clone(), opts, hooks);
    guest.start();
    run_until(&mut ts, &guest_socket, "the welcome", |_| {
        app.welcomes.borrow().len() == 1
    });
    relay.cut_guests();
    guest_socket.pump();
    guest_socket.reconnect_now();
    run_until(&mut ts, &guest_socket, "the second welcome", |_| {
        app.welcomes.borrow().len() == 2
    });
    assert!(guest.send_prompt("one", &[], None, None));
    run_until(&mut ts, &guest_socket, "the prompt", |ts| {
        ts.reports("prompt") == 1
    });
    relay.cut_host();
    run_until(&mut ts, &guest_socket, "the new dial", |ts| {
        ts.reports("dial") == 1
    });
    ts.redial(&relay, "host");
    assert!(guest.send_prompt("two", &[], None, None));
    run_until(&mut ts, &guest_socket, "the second prompt", |ts| {
        ts.reports("prompt") == 2
    });
}
