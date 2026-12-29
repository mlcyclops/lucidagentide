// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The chat area over the real [`ApiEngine`] and a scripted HTTP engine on loopback: an ask shows
//! and is answered while its turn still runs, a dropped stream re-attaches until it succeeds, and
//! no request (each carries the engine token) leaves while the engine is down.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui::{Key, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use lucid_ui::areas::chat::ChatArea;
use lucid_ui::areas::chat::turn_end::REATTACHING;
use lucid_ui::areas::{Area, AreaCtx, Engine, Requests, StreamCall, StreamItem};
use lucid_ui::engine::ApiEngine;

const POLICY: &str = r#"{"ok":true,"data":{"enabled":false}}"#;
const SNAP: &str = r#"{"type":"turn-snapshot","snapshot":{"turnId":"t1","running":true,"startedAt":1,"sessionId":"s","pending":[],"text":"","prompt":"p"}}"#;
const SNAP_PART: &str = r#"{"type":"turn-snapshot","snapshot":{"turnId":"t1","running":true,"startedAt":1,"sessionId":"s","pending":[],"text":"Part","prompt":"p"}}"#;

/// The requests a [`serve`] engine read, as `(path, body)`.
type Log = Arc<Mutex<Vec<(String, String)>>>;

/// One request of the scripted engine.
struct Req {
    path: String,
    body: String,
    /// How many requests to this path came before.
    nth: usize,
    socket: TcpStream,
}

impl Req {
    /// Starts an NDJSON reply that lasts until the socket closes.
    fn stream(&mut self, lines: &[&str]) {
        let _ = self.socket.write_all(
            b"HTTP/1.1 200 OK\r\ncontent-type: application/x-ndjson\r\nconnection: close\r\n\r\n",
        );
        self.lines(lines);
    }

    fn lines(&mut self, lines: &[&str]) {
        for l in lines {
            let _ = writeln!(self.socket, "{l}");
        }
    }

    fn json(&mut self, status: &str, body: &str) {
        let _ = write!(
            self.socket,
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
    }
}

/// An engine on loopback that hands every request to `handle` on its own thread. Dropping the
/// request closes its connection.
fn serve(handle: impl Fn(Req) + Send + Sync + 'static) -> (u16, Log) {
    let l = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = l.local_addr().expect("addr").port();
    let log = Log::default();
    let (seen, handle) = (Arc::clone(&log), Arc::new(handle));
    std::thread::spawn(move || {
        for s in l.incoming() {
            let (seen, handle) = (Arc::clone(&seen), Arc::clone(&handle));
            std::thread::spawn(move || {
                if let Some((path, body, socket)) = s.ok().and_then(read) {
                    let nth = {
                        let mut seen = seen.lock().expect("log");
                        let nth = seen.iter().filter(|(p, _)| *p == path).count();
                        seen.push((path.clone(), body.clone()));
                        nth
                    };
                    handle(Req {
                        path,
                        body,
                        nth,
                        socket,
                    });
                }
            });
        }
    });
    (port, log)
}

/// Reads one request.
fn read(mut s: TcpStream) -> Option<(String, String, TcpStream)> {
    let (mut buf, mut req) = (vec![0_u8; 8192], Vec::new());
    loop {
        let n = s.read(&mut buf).ok().filter(|n| *n > 0)?;
        req.extend_from_slice(&buf[..n]);
        let text = String::from_utf8_lossy(&req).into_owned();
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let len = head
            .to_ascii_lowercase()
            .lines()
            .find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok())
            .unwrap_or(0_usize);
        if body.len() >= len {
            let path = head.split(' ').nth(1)?.to_owned();
            return Some((path, body.to_owned(), s));
        }
    }
}

fn bodies(log: &Log, path: &str) -> Vec<String> {
    log.lock()
        .expect("log")
        .iter()
        .filter(|(p, _)| p == path)
        .map(|(_, b)| b.clone())
        .collect()
}

fn engine(port: u16) -> ApiEngine {
    let client = lucid_api::Client::new(port, "TOKEN").expect("client");
    let e = ApiEngine::new(client, Arc::new(|| {})).expect("engine");
    e.mark_up();
    e
}

struct Direct {
    area: ChatArea,
    requests: Requests,
    engine: ApiEngine,
}

fn direct(engine: ApiEngine) -> Harness<'static, Direct> {
    let state = Direct {
        area: ChatArea::default(),
        requests: Requests::default(),
        engine,
    };
    let mut h = Harness::builder()
        .with_size(Vec2::new(1320.0, 860.0))
        .build_ui_state(
            |ui, s: &mut Direct| {
                let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
                s.area.composer_ui(ui, &ctx);
                s.area.ui(ui, &ctx);
            },
            state,
        );
    h.step();
    h
}

fn send(h: &mut Harness<'static, Direct>, prompt: &str) {
    h.get_by_role(Role::MultilineTextInput).focus();
    h.step();
    h.get_by_role(Role::MultilineTextInput).type_text(prompt);
    h.step();
    h.key_press(Key::Enter);
    h.step();
}

/// Draws frames until `done`, for at most 15 real seconds.
#[track_caller]
fn until(
    h: &mut Harness<'static, Direct>,
    what: &str,
    done: impl Fn(&Harness<'static, Direct>) -> bool,
) {
    let end = Instant::now() + Duration::from_secs(15);
    while !done(h) {
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Duration::from_millis(10));
        h.step();
    }
}

fn has(h: &Harness<'static, Direct>, label: &str) -> bool {
    h.query_by_label(label).is_some()
}

#[test]
fn an_ask_shows_mid_turn_and_its_answer_lets_the_turn_finish() {
    // APPA-254, APPA-265, APPA-266
    const ASK: &str = r#"{"type":"permission","id":"w1","tool":"fetch","detail":"d","egress":true,"url":"https://ask.example","options":[{"optionId":"ok","name":"Allow once","kind":"allow_once"},{"optionId":"no","name":"Deny it","kind":"reject_once"}]}"#;
    let (answered, answer) = mpsc::channel::<()>();
    let answer = Mutex::new(answer);
    let (port, log) = serve(move |mut r| match r.path.as_str() {
        "/api/chat" => {
            r.stream(&[SNAP, ASK]);
            // The turn waits for the user, as the engine does in Ask mode.
            if answer.lock().expect("lock").recv().is_ok() {
                r.lines(&[r#"{"type":"done","text":"Visited."}"#]);
            }
        }
        "/api/chat/permission" => {
            assert!(r.body.contains(r#""optionId":"ok""#), "{}", r.body);
            r.json("200 OK", r#"{"ok":true,"data":{"resolved":true}}"#);
            let _ = answered.send(());
        }
        _ => r.json("200 OK", POLICY),
    });
    let mut h = direct(engine(port));
    send(&mut h, "visit it");
    until(&mut h, "the ask", |h| has(h, "https://ask.example"));
    assert!(has(&h, "Stop"), "the turn still runs");
    until(&mut h, "the card takes a press", |h| {
        !h.get_by_label("Allow once").accesskit_node().is_disabled()
    });
    h.get_by_label("Allow once").click();
    until(&mut h, "the answer", |h| has(h, "Visited."));
    // The answer's own reply is a second request: it may land after the turn's last line.
    until(&mut h, "the card left the dock", |h| {
        !has(h, "https://ask.example")
    });
    assert!(has(&h, "Send"), "settled");
    assert_eq!(bodies(&log, "/api/chat/permission").len(), 1);
}

#[test]
fn a_dropped_stream_reattaches_until_one_try_succeeds() {
    let (port, log) = serve(|mut r| match (r.path.as_str(), r.nth) {
        ("/api/chat", _) => r.stream(&[SNAP, r#"{"type":"token","text":"Part"}"#]),
        // The first try finds nobody, the second a busy engine.
        ("/api/chat/attach", 0) => {}
        ("/api/chat/attach", 1) => r.json("503 Service Unavailable", "{}"),
        ("/api/chat/attach", _) => {
            r.stream(&[SNAP_PART, r#"{"type":"done","text":"Part two"}"#]);
        }
        _ => r.json("200 OK", POLICY),
    });
    let mut h = direct(engine(port));
    send(&mut h, "q");
    until(&mut h, "the re-attach phase", |h| has(h, REATTACHING));
    until(&mut h, "the rest of the turn", |h| has(h, "Part two"));
    assert!(!has(&h, "Reconnect"), "no Reconnect needed");
    assert_eq!(
        bodies(&log, "/api/chat/attach"),
        [r#"{"turnId":"t1"}"#; 3],
        "the same turn, three tries"
    );
    assert_eq!(bodies(&log, "/api/chat").len(), 1, "never sent again");
}

/// Marks the engine down once the first connection dropped, then waits longer than two retries.
fn drop_then_down(e: &ApiEngine, log: &Log) -> lucid_ui::areas::EngineStream {
    let s = e.stream(StreamCall::Send(lucid_api::SendPrompt::new("q")));
    let end = Instant::now() + Duration::from_secs(10);
    while !s.poll().iter().any(|i| {
        matches!(
            i,
            StreamItem::Event(lucid_api::ChatEvent::Connection { .. })
        )
    }) {
        assert!(Instant::now() < end, "the stream never dropped");
        std::thread::sleep(Duration::from_millis(5));
    }
    e.mark_down();
    std::thread::sleep(Duration::from_millis(2_500));
    assert_eq!(log.lock().expect("log").len(), 1, "sent while down");
    s
}

fn ended(s: &lucid_ui::areas::EngineStream) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        if s.poll()
            .iter()
            .any(|i| matches!(i, StreamItem::End(Ok(()))))
        {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// `mark_up` is what the app calls once the new engine passed the nonce check.
#[test]
fn no_retry_leaves_while_the_engine_is_down() {
    let (port, log) = serve(|mut r| match r.path.as_str() {
        "/api/chat" => r.stream(&[SNAP]),
        _ => r.stream(&[SNAP_PART, r#"{"type":"done"}"#]),
    });
    let e = engine(port);
    let s = drop_then_down(&e, &log);
    e.mark_up();
    assert!(ended(&s), "re-attached once the engine is up");
    assert_eq!(bodies(&log, "/api/chat/attach"), [r#"{"turnId":"t1"}"#]);
}

/// Stop while the engine counts as down: nothing goes out, the read ends for good, and the user is told that the agent
/// was not reached. Once the engine is up, Stop reaches it.
#[test]
fn stop_while_the_engine_is_down_says_so_and_arrives_once_it_is_up() {
    let (port, log) = serve(|mut r| match r.path.as_str() {
        "/api/chat/cancel" => r.json("200 OK", r#"{"ok":true,"data":{"cancelled":true}}"#),
        _ => r.stream(&[SNAP]),
    });
    let e = engine(port);
    let s = drop_then_down(&e, &log);
    s.cancel();
    let seen = |want: fn(&StreamItem) -> bool| {
        let end = Instant::now() + Duration::from_secs(10);
        let mut all = Vec::new();
        while !all.iter().any(want) {
            assert!(Instant::now() < end, "not seen: {all:?}");
            std::thread::sleep(Duration::from_millis(5));
            all.extend(s.poll());
        }
        all
    };
    let first = seen(|i| matches!(i, StreamItem::End(Ok(()))));
    let told = |i: &StreamItem| matches!(i, StreamItem::Stopped(Err(_)));
    assert!(first.iter().any(told), "it does not know: {first:?}");
    assert_eq!(log.lock().expect("log").len(), 1, "nothing goes out");
    e.mark_up();
    seen(|i| matches!(i, StreamItem::Stopped(Ok(()))));
    std::thread::sleep(Duration::from_millis(1_500));
    let paths: Vec<_> = log
        .lock()
        .expect("log")
        .iter()
        .map(|(p, _)| p.clone())
        .collect();
    assert_eq!(paths, ["/api/chat", "/api/chat/cancel"], "nothing resumes");
}

/// Every item of `s` until one is a confirmed Stop.
fn until_stopped(s: &lucid_ui::areas::EngineStream) -> Vec<StreamItem> {
    let end = Instant::now() + Duration::from_secs(10);
    let mut all = Vec::new();
    while !all.iter().any(|i| matches!(i, StreamItem::Stopped(Ok(())))) {
        assert!(Instant::now() < end, "not stopped: {all:?}");
        std::thread::sleep(Duration::from_millis(5));
        all.extend(s.poll());
    }
    all
}

/// Two Stops while the engine counts as down are one: the user reads once that the agent was not reached, and the
/// engine gets one cancel for the turn once it is up.
#[test]
fn two_stops_while_the_engine_is_down_are_told_once_and_sent_once() {
    let (port, log) = serve(|mut r| match r.path.as_str() {
        "/api/chat/cancel" => r.json("200 OK", r#"{"ok":true,"data":{"cancelled":true}}"#),
        _ => r.stream(&[SNAP]),
    });
    let e = engine(port);
    let s = drop_then_down(&e, &log);
    s.cancel();
    s.cancel();
    std::thread::sleep(Duration::from_millis(200));
    let mut all = s.poll();
    e.mark_up();
    all.extend(until_stopped(&s));
    std::thread::sleep(Duration::from_millis(500));
    all.extend(s.poll());
    let count = |want: fn(&StreamItem) -> bool| all.iter().filter(|i| want(i)).count();
    assert_eq!(
        count(|i| matches!(i, StreamItem::Stopped(Err(_)))),
        1,
        "{all:?}"
    );
    assert_eq!(
        count(|i| matches!(i, StreamItem::Stopped(Ok(())))),
        1,
        "{all:?}"
    );
    assert_eq!(bodies(&log, "/api/chat/cancel"), [r#"{"turnId":"t1"}"#]);
    // A Stop after that is a new one, and goes out at once.
    s.cancel();
    let end = Instant::now() + Duration::from_secs(10);
    while bodies(&log, "/api/chat/cancel").len() < 2 {
        assert!(Instant::now() < end, "the later Stop was not sent");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The engine that came up does not know the turn (HTTP 409): it is a new one, and the turn ended with the old one. The
/// chat is told that the turn is stopped, not left with "the agent may still be working".
#[test]
fn a_stop_that_waited_for_a_new_engine_ends_as_stopped() {
    let (port, log) = serve(|mut r| match r.path.as_str() {
        "/api/chat/cancel" => r.json("409 Conflict", r#"{"ok":false,"error":"no such turn"}"#),
        _ => r.stream(&[SNAP]),
    });
    let e = engine(port);
    let s = drop_then_down(&e, &log);
    s.cancel();
    e.mark_up();
    let all = until_stopped(&s);
    let told = |i: &&StreamItem| matches!(i, StreamItem::Stopped(Err(_)));
    assert_eq!(all.iter().filter(told).count(), 1, "{all:?}");
    assert_eq!(bodies(&log, "/api/chat/cancel").len(), 1);
}
