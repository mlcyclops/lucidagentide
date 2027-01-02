// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! [`ApiEngine`]: the [`Engine`] the window calls, over `lucid-api`.
//!
//! A background tokio runtime owns the HTTP client; the UI thread only queues work and reads
//! results on a later frame. Every reply and every stream event requests an egui repaint. The
//! per-launch token lives inside the [`lucid_api::Client`] the app hands in and is never read
//! here: areas see paths and bodies only.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use lucid_api::{ApiError, Chat, Client};
use tokio::sync::watch;

use crate::areas::{
    Engine, EngineCall, EngineError, EngineReply, EngineStream, Method, StreamCall, StreamSink,
};

/// How long [`ApiEngine::ask`] waits. The routes it is for answer at once.
const ASK_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// How often [`ApiEngine::ask_while`] looks up from its wait.
const LOOK: std::time::Duration = std::time::Duration::from_millis(100);

/// Wakes the UI thread (egui's `Context::request_repaint`).
pub type Repaint = Arc<dyn Fn() + Send + Sync>;

/// An [`Engine`] backed by the real engine through `lucid-api`. Cheap to clone; clones share the
/// runtime, the client, the chat turn state and the running flag.
#[derive(Clone)]
pub struct ApiEngine {
    rt: Arc<tokio::runtime::Runtime>,
    client: Client,
    chat: Chat,
    running: watch::Sender<bool>,
    repaint: Repaint,
    /// For [`Engine::take_notes`].
    notes: Arc<Mutex<Vec<String>>>,
}

/// The note beside an answer that says yes.
fn saved_note(body: &str) -> Option<String> {
    if !body.contains("\"savedNote\"") {
        return None;
    }
    let answer: serde_json::Value = serde_json::from_str(body).ok()?;
    let note = answer.get("savedNote")?.as_str()?;
    (answer.get("ok") == Some(&true.into())).then(|| note.to_owned())
}

impl std::fmt::Debug for ApiEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApiEngine")
            .field("client", &self.client)
            .field("running", &self.is_running())
            .finish_non_exhaustive()
    }
}

/// The user-facing line of an API failure ([`ApiError`]'s `Display` never carries a body or the
/// token).
fn failed(e: &ApiError) -> EngineError {
    EngineError::Failed(e.to_string())
}

/// Why nothing goes out while the engine is down: its port may belong to another program until a
/// new engine has passed the nonce check.
fn down() -> EngineError {
    EngineError::Failed("the engine is not running".into())
}

/// Stop while the engine is down: nothing was sent, so nobody knows whether the agent has stopped.
fn not_told() -> EngineError {
    EngineError::Failed(
        "the engine is not running, so it was not told to stop, and the agent may still be working"
            .into(),
    )
}

impl ApiEngine {
    /// An engine over `client` that calls `repaint` whenever a result lands. Not running until
    /// [`ApiEngine::mark_up`] says so (the app does once the health handshake passed).
    ///
    /// # Errors
    ///
    /// The background runtime could not be started.
    pub fn new(client: Client, repaint: Repaint) -> std::io::Result<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("lucid-engine-io")
            .enable_all()
            .build()?;
        Ok(Self {
            rt: Arc::new(rt),
            chat: Chat::new(client.clone()),
            client,
            running: watch::Sender::new(false),
            repaint,
            notes: Arc::default(),
        })
    }

    /// Marks the engine up (its health handshake passed), for [`Engine::is_running`] and the
    /// status line.
    pub fn mark_up(&self) {
        self.running.send_replace(true);
        (self.repaint)();
    }

    /// Marks the engine down (starting, restarting or exited).
    pub fn mark_down(&self) {
        self.running.send_replace(false);
        (self.repaint)();
    }

    /// Calls the engine and waits for its answer, without asking for a frame: for a thread of the app's own, never the
    /// window's.
    ///
    /// # Errors
    ///
    /// As [`Engine::call`] replies.
    pub fn ask(&self, call: EngineCall) -> Result<String, EngineError> {
        self.ask_while(call, ASK_LIMIT, &mut || ())
    }

    /// As [`ApiEngine::ask`], for an answer that may take until `limit`. `meanwhile` runs on this thread ten times a
    /// second until it is there; it must not call the engine.
    ///
    /// # Errors
    ///
    /// As [`Engine::call`] replies.
    pub fn ask_while(
        &self,
        call: EngineCall,
        limit: std::time::Duration,
        meanwhile: &mut dyn FnMut(),
    ) -> Result<String, EngineError> {
        if !self.is_running() {
            return Err(down());
        }
        self.rt.block_on(async {
            let sent = tokio::time::timeout(limit, Self::send(&self.client, call));
            let mut sent = std::pin::pin!(sent);
            loop {
                match tokio::time::timeout(LOOK, &mut sent).await {
                    Ok(Ok(answer)) => return answer,
                    Ok(Err(_)) => {
                        return Err(EngineError::Failed("the engine did not answer".into()));
                    }
                    Err(_) => meanwhile(),
                }
            }
        })
    }

    /// Asks for a frame: something changed that the window reads itself.
    pub fn wake(&self) {
        (self.repaint)();
    }

    async fn send(client: &Client, call: EngineCall) -> Result<String, EngineError> {
        let req = match call.method {
            Method::Get => client.get(&call.path),
            Method::Post => {
                client.post_bytes(&call.path, call.body.unwrap_or_default().into_bytes())
            }
            // ponytail: no area issues PUT or DELETE yet and lucid-api has no builder for them;
            // add them to `Client` when the first area needs one.
            _ => {
                return Err(EngineError::Failed(
                    "this request type is not supported".into(),
                ));
            }
        };
        let res = req
            .send()
            .await
            .map_err(|e| failed(&ApiError::Transport(e)))?;
        let res = Client::check_status(res).await.map_err(|e| failed(&e))?;
        res.text()
            .await
            .map_err(|e| failed(&ApiError::Transport(e)))
    }
}

impl ApiEngine {
    /// Feeds `sink` each line of the answer as it arrives. The status is not checked, as
    /// `askLucidStream` reads the body of a refusal too.
    async fn read_lines(
        client: &Client,
        path: &str,
        body: String,
        sink: &StreamSink,
        repaint: &Repaint,
    ) -> Result<(), EngineError> {
        let transport = |e| failed(&ApiError::Transport(e));
        let mut res = client
            .post_bytes(path, body.into_bytes())
            .send()
            .await
            .map_err(transport)?;
        let mut buf = Vec::new();
        while let Some(chunk) = res.chunk().await.map_err(transport)? {
            // Only the new bytes can hold a newline.
            let mut from = buf.len();
            buf.extend_from_slice(&chunk);
            let mut done = 0;
            while let Some(nl) = buf[from..].iter().position(|&b| b == b'\n') {
                sink.line(String::from_utf8_lossy(&buf[done..from + nl]).into_owned());
                from += nl + 1;
                done = from;
            }
            if done > 0 {
                buf.drain(..done);
                repaint();
            }
        }
        if !buf.is_empty() {
            sink.line(String::from_utf8_lossy(&buf).into_owned());
        }
        Ok(())
    }
}

impl Engine for ApiEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let client = self.client.clone();
        let repaint = Arc::clone(&self.repaint);
        let up = self.is_running();
        let notes = matches!(call.method, Method::Post).then(|| Arc::clone(&self.notes));
        self.rt.spawn(async move {
            let answer = if up {
                Self::send(&client, call).await
            } else {
                Err(down())
            };
            if let (Some(notes), Ok(body)) = (notes, &answer) {
                let mut notes = notes.lock().unwrap_or_else(PoisonError::into_inner);
                notes.extend(saved_note(body));
            }
            reply(answer);
            repaint();
        });
    }

    fn is_running(&self) -> bool {
        *self.running.borrow()
    }

    fn take_notes(&self) -> Vec<String> {
        std::mem::take(&mut *self.notes.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn src_url(&self, path_and_query: &str) -> Option<String> {
        self.is_running()
            .then(|| self.client.src_url(path_and_query))
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        let (stream, sink) = EngineStream::new();
        let repaint = Arc::clone(&self.repaint);
        if !self.is_running() {
            // Nothing was sent, so no turn can be running.
            sink.finish(Err(EngineError::NotStarted));
            repaint();
            return stream;
        }
        // Registered here, not on the runtime, so turns follow the order of the clicks and a Stop
        // right after Send stops this turn.
        let turn = match call {
            StreamCall::Send(p) => self.chat.begin_prompt(&p),
            StreamCall::Attach { turn_id } => match self.chat.begin_attach(turn_id.as_deref()) {
                Ok(turn) => turn,
                Err(e) => {
                    sink.finish(Err(failed(&e)));
                    repaint();
                    return stream;
                }
            },
            StreamCall::Lines { path, body } => {
                let client = self.client.clone();
                let detached = sink.clone();
                let reader = self.rt.spawn(async move {
                    let r = Self::read_lines(&client, &path, body, &sink, &repaint).await;
                    sink.finish(r);
                    repaint();
                });
                detached.on_detach(move || reader.abort());
                return stream;
            }
        };
        let turn = turn.while_up(self.running.subscribe());
        let stop = turn.stop();
        // A handle, not the runtime: the hook may be dropped on a runtime thread.
        let rt = self.rt.handle().clone();
        let running = self.running.subscribe();
        let wake = Arc::clone(&repaint);
        // A Stop of this turn waits for the engine to be up.
        let waits = Arc::new(AtomicBool::new(false));
        sink.on_cancel(move |sink| {
            let up = *running.borrow();
            if !up {
                // The user has read it already, and one cancel for the turn is enough.
                if waits.swap(true, Ordering::SeqCst) {
                    return;
                }
                // Nothing goes out to a port that may be another program's. The read ends, so that it does not
                // resume with the next engine, and the user reads that the agent was not reached.
                stop.end_read();
                sink.stopped(Err(not_told()));
                wake();
            }
            // `ChatStop::cancel` ends the read at once, then asks the engine to stop the same turn. An engine that
            // counted as down is asked as soon as it is up: if it is the same one, it still runs the turn, and a new
            // one answers that it knows no such turn (HTTP 409). That turn ended with its engine, so it is stopped.
            let (stop, wake, mut running) = (stop.clone(), Arc::clone(&wake), running.clone());
            let waits = Arc::clone(&waits);
            rt.spawn(async move {
                if running.wait_for(|up| *up).await.is_err() {
                    return;
                }
                let r = stop.cancel().await;
                let gone = !up && matches!(r, Err(ApiError::Status { status: 409, .. }));
                if !up {
                    waits.store(false, Ordering::SeqCst);
                }
                if gone {
                    sink.stopped(Ok(()));
                    wake();
                } else if up || r.is_ok() {
                    sink.stopped(r.map(drop).map_err(|e| failed(&e)));
                    wake();
                }
            });
        });
        let detached = sink.clone();
        let reader = self.rt.spawn(async move {
            let on_event = {
                let sink = sink.clone();
                let repaint = Arc::clone(&repaint);
                move |ev| {
                    sink.push(ev);
                    repaint();
                }
            };
            let r = turn.read(on_event).await;
            sink.finish(r.map_err(|e| failed(&e)));
            repaint();
        });
        detached.on_detach(move || reader.abort());
        stream
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::atomic::Ordering;
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;
    use crate::areas::StreamItem;

    /// A one-shot HTTP server on loopback: answers the first request with `status` and `body`
    /// and returns the raw request it read.
    fn serve_once(
        status: &'static str,
        ctype: &'static str,
        body: &'static str,
    ) -> (u16, mpsc::Receiver<String>) {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = l.local_addr().expect("addr").port();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().expect("accept");
            s.set_read_timeout(Some(Duration::from_millis(500)))
                .expect("timeout");
            let mut buf = vec![0_u8; 8192];
            let mut req = Vec::new();
            while let Ok(n) = s.read(&mut buf) {
                if n == 0 {
                    break;
                }
                req.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&req);
                if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                    let len = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    if rest.len() >= len {
                        break;
                    }
                }
            }
            let _ = write!(
                s,
                "HTTP/1.1 {status}\r\ncontent-type: {ctype}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = tx.send(String::from_utf8_lossy(&req).into_owned());
        });
        (port, rx)
    }

    fn engine(port: u16) -> (ApiEngine, Arc<std::sync::atomic::AtomicU32>) {
        let wakes = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let w = Arc::clone(&wakes);
        let e = ApiEngine::new(
            Client::new(port, "TOKEN-MARKER-7").expect("client"),
            Arc::new(move || {
                w.fetch_add(1, Ordering::SeqCst);
            }),
        )
        .expect("engine");
        e.mark_up();
        wakes.store(0, Ordering::SeqCst);
        (e, wakes)
    }

    #[test]
    fn a_note_beside_a_saved_change_is_given_once() {
        let answer = r#"{"ok":true,"data":1,"savedNote":"Not yet."}"#;
        let (port, _req) = serve_once("200 OK", "application/json", answer);
        let (e, _) = engine(port);
        let (tx, rx) = mpsc::channel();
        e.call(
            EngineCall::post("/api/x", "{}"),
            Box::new(move |r| tx.send(r).expect("send")),
        );
        let got = rx.recv_timeout(Duration::from_secs(10)).expect("reply");
        assert_eq!(got, Ok(answer.to_owned()));
        assert_eq!(e.take_notes(), ["Not yet."]);
        assert_eq!(e.take_notes(), Vec::<String>::new());
        assert_eq!(saved_note(r#"{"ok":false,"savedNote":"no"}"#), None);
        assert_eq!(saved_note(r#"{"ok":true,"data":{"savedNote":"no"}}"#), None);
    }

    #[test]
    fn call_sends_the_token_and_replies_with_the_body_then_repaints() {
        let (port, req) = serve_once("200 OK", "application/json", r#"{"ok":true}"#);
        let (e, wakes) = engine(port);
        let (tx, rx) = mpsc::channel();
        e.call(
            EngineCall::post("/api/x", r#"{"a":1}"#),
            Box::new(move |r| tx.send(r).expect("send")),
        );
        let got = rx.recv_timeout(Duration::from_secs(10)).expect("reply");
        assert_eq!(got, Ok(r#"{"ok":true}"#.to_owned()));
        let raw = req.recv_timeout(Duration::from_secs(10)).expect("request");
        assert!(raw.starts_with("POST /api/x "), "{raw}");
        assert!(raw.contains("x-lucid-token: TOKEN-MARKER-7"), "{raw}");
        assert!(raw.ends_with(r#"{"a":1}"#), "{raw}");
        // The repaint follows the reply on the same task.
        for _ in 0..100 {
            if wakes.load(Ordering::SeqCst) > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(wakes.load(Ordering::SeqCst) > 0);
        assert!(!format!("{e:?}").contains("TOKEN-MARKER-7"));
    }

    #[test]
    fn a_long_wait_keeps_looking_up_and_ends_with_the_answer_or_the_limit() {
        // It takes the connection, and answers nothing before it is told to.
        let l = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = l.local_addr().expect("addr").port();
        let (go, told) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            let _ = told.recv();
            // The first call was given up; the second is the one that is answered.
            for s in l.incoming().take(2) {
                let mut s = s.expect("accept");
                let _ = s.read(&mut [0_u8; 8192]);
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok"
                );
            }
        });
        let (e, _) = engine(port);
        let call = || EngineCall::get("/api/x");
        let given_up = e.ask_while(call(), Duration::from_millis(250), &mut || ());
        let why = EngineError::Failed("the engine did not answer".into());
        assert_eq!(given_up, Err(why));

        let mut looks = 0;
        let answer = e.ask_while(call(), Duration::from_secs(20), &mut || {
            looks += 1;
            if looks == 3 {
                go.send(()).expect("it waits");
            }
        });
        assert_eq!((answer.as_deref(), looks >= 3), (Ok("ok"), true));
    }

    #[test]
    fn call_failure_is_a_short_line_without_the_body() {
        let (port, _req) = serve_once(
            "500 Internal Server Error",
            "application/json",
            r#"{"error":"boom","secret":"BODY-MARKER"}"#,
        );
        let (e, _) = engine(port);
        let (tx, rx) = mpsc::channel();
        e.call(
            EngineCall::get("/api/x"),
            Box::new(move |r| tx.send(r).expect("send")),
        );
        let got = rx.recv_timeout(Duration::from_secs(10)).expect("reply");
        let Err(EngineError::Failed(why)) = got else {
            panic!("expected a failure, got {got:?}");
        };
        assert!(why.contains("500"), "{why}");
        assert!(!why.contains("BODY-MARKER"), "{why}");
    }

    #[test]
    fn stream_delivers_ndjson_events_then_the_end() {
        let (port, req) = serve_once(
            "200 OK",
            "application/x-ndjson",
            "{\"type\":\"token\",\"text\":\"Hel\"}\n{\"type\":\"token\",\"text\":\"lo\"}\n{\"type\":\"done\",\"text\":\"Hello\"}\n",
        );
        let (e, _) = engine(port);
        let s = e.stream(StreamCall::Send(lucid_api::SendPrompt::new("hi")));
        let mut items = Vec::new();
        for _ in 0..500 {
            items.extend(s.poll());
            if matches!(items.last(), Some(StreamItem::End(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(items.last(), Some(&StreamItem::End(Ok(()))), "{items:?}");
        let tokens: String = items
            .iter()
            .filter_map(|i| match i {
                StreamItem::Event(lucid_api::ChatEvent::Token(t)) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(tokens, "Hello");
        let raw = req.recv_timeout(Duration::from_secs(10)).expect("request");
        assert!(raw.starts_with("POST /api/chat "), "{raw}");
    }

    /// Runs `stream` to its end.
    fn drain(s: &EngineStream) {
        for _ in 0..500 {
            if matches!(s.poll().last(), Some(StreamItem::End(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the stream did not end");
    }

    /// Answers every request with a finished turn and logs it.
    fn serve_turns() -> (u16, mpsc::Receiver<String>) {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = l.local_addr().expect("addr").port();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.expect("accept");
                let mut buf = vec![0_u8; 8192];
                let mut req = String::new();
                // The bodies here end with the JSON object.
                while !req.ends_with('}') {
                    let n = s.read(&mut buf).expect("read");
                    if n == 0 {
                        break;
                    }
                    req.push_str(&String::from_utf8_lossy(&buf[..n]));
                }
                let body = "{\"type\":\"done\",\"text\":\"ok\"}\n";
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/x-ndjson\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                if tx.send(req).is_err() {
                    return;
                }
            }
        });
        (port, rx)
    }

    fn body(raw: &str) -> serde_json::Value {
        let (_, body) = raw.split_once("\r\n\r\n").expect("body");
        serde_json::from_str(body).expect("json")
    }

    #[test]
    fn stop_on_an_old_turn_names_that_turn_and_not_the_current_one() {
        let (port, req) = serve_turns();
        let next = || req.recv_timeout(Duration::from_secs(10)).expect("request");
        let (e, _) = engine(port);
        let a = e.stream(StreamCall::Send(lucid_api::SendPrompt::new("a")));
        drain(&a);
        let first = body(&next());
        let b = e.stream(StreamCall::Send(lucid_api::SendPrompt::new("b")));
        drain(&b);
        let second = body(&next());
        assert_ne!(first["requestId"], second["requestId"]);
        a.cancel();
        let stop = next();
        assert!(stop.starts_with("POST /api/chat/cancel "), "{stop}");
        assert_eq!(body(&stop)["requestId"], first["requestId"]);
    }

    #[test]
    fn stop_on_an_attach_without_a_turn_sends_nothing() {
        let (port, req) = serve_turns();
        let (e, _) = engine(port);
        let s = e.stream(StreamCall::Attach { turn_id: None });
        drain(&s);
        s.cancel();
        assert!(req.recv_timeout(Duration::from_millis(500)).is_err());
    }

    /// A down engine gets nothing: its port may belong to another program by now.
    #[test]
    fn nothing_is_sent_while_the_engine_is_down() {
        let (port, req) = serve_turns();
        let (e, _) = engine(port);
        e.mark_down();
        let (tx, rx) = mpsc::channel();
        e.call(
            EngineCall::post("/api/x", "{}"),
            Box::new(move |r| tx.send(r).expect("send")),
        );
        let got = rx.recv_timeout(Duration::from_secs(10)).expect("reply");
        assert!(matches!(got, Err(EngineError::Failed(_))), "{got:?}");
        drain(&e.stream(StreamCall::Send(lucid_api::SendPrompt::new("a"))));
        assert!(req.recv_timeout(Duration::from_millis(500)).is_err());
    }

    /// Leaving a view drops its stream (`detachChat`): the read stops, the turn is not cancelled.
    #[test]
    fn dropping_a_stream_closes_its_connection_without_cancelling() {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = l.local_addr().expect("addr").port();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().expect("accept");
            let mut buf = vec![0_u8; 8192];
            let _ = s.read(&mut buf).expect("request");
            // A turn that never ends: one event, then silence until the client hangs up.
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\ncontent-type: application/x-ndjson\r\n\r\n{{\"type\":\"token\",\"text\":\"a\"}}\n"
            );
            while s.read(&mut buf).is_ok_and(|n| n > 0) {}
            tx.send(()).expect("closed");
            // A cancel would be a second connection.
            l.set_nonblocking(true).expect("nonblocking");
            std::thread::sleep(Duration::from_millis(500));
            assert!(l.accept().is_err(), "the turn was cancelled");
            tx.send(()).expect("not cancelled");
        });
        let (e, _) = engine(port);
        let s = e.stream(StreamCall::Send(lucid_api::SendPrompt::new("a")));
        for _ in 0..500 {
            if !s.poll().is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(s);
        rx.recv_timeout(Duration::from_secs(10)).expect("closed");
        rx.recv_timeout(Duration::from_secs(10))
            .expect("not cancelled");
    }

    #[test]
    fn put_is_refused_honestly() {
        let (e, _) = engine(9);
        let (tx, rx) = mpsc::channel();
        let mut c = EngineCall::get("/api/x");
        c.method = Method::Put;
        e.call(c, Box::new(move |r| tx.send(r).expect("send")));
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(10)).expect("reply"),
            Err(EngineError::Failed(_))
        ));
    }

    /// The first line is delivered while the server still holds the rest of the answer back.
    #[test]
    fn a_lines_stream_delivers_each_line_as_it_arrives() {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = l.local_addr().expect("addr").port();
        let (go, wait) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().expect("accept");
            let _ = s.read(&mut [0_u8; 8192]);
            let _ = write!(s, "HTTP/1.1 200 OK\r\nconnection: close\r\n\r\none\ntw");
            let _ = wait.recv_timeout(Duration::from_secs(10));
            let _ = write!(s, "o\nthree");
        });
        let (e, _) = engine(port);
        let s = e.stream(StreamCall::Lines {
            path: "/api/x".into(),
            body: "{}".into(),
        });
        let mut got = Vec::new();
        let mut until = |n: usize| {
            for _ in 0..1000 {
                got.extend(s.poll());
                if got.len() >= n {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            got.clone()
        };
        let line = |l: &str| StreamItem::Line(l.to_owned());
        assert_eq!(until(1), [line("one")]);
        go.send(()).expect("server waits");
        assert_eq!(
            until(4),
            [
                line("one"),
                line("two"),
                line("three"),
                StreamItem::End(Ok(()))
            ]
        );
    }
}
