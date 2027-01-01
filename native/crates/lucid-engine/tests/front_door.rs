// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The front door against a small engine made for the test.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{
    Conn, Folder, SmallEngine, api_routes, door, door_to, header, prove, repo, soon, status, up,
    who,
};
use lucid_engine::engine::{Engine, EngineState, Lifeline};
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::Limits;
use tokio::sync::{Mutex, mpsc, oneshot};
use tokio::time::Instant;

const OK: &str = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";

fn get(host: &str, target: &str) -> String {
    format!("GET {target} HTTP/1.1\r\nHost: {host}\r\n\r\n")
}

fn post(host: &str, target: &str, body: &str) -> String {
    format!(
        "POST {target} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

/// An engine that answers `answer` to everything and hands on what it got.
async fn recorder(
    answer: &'static [u8],
) -> (SmallEngine, mpsc::UnboundedReceiver<(String, Vec<u8>)>) {
    let (seen, got) = mpsc::unbounded_channel();
    let engine = SmallEngine::start(move |mut c| {
        let seen = seen.clone();
        async move {
            while let Some(head) = c.head().await {
                let body = c.body(&head).await;
                let _ = seen.send((head, body));
                c.send(answer).await;
            }
        }
    })
    .await;
    (engine, got)
}

#[tokio::test]
async fn both_messages_pass_byte_for_byte() {
    const REPLY: &[u8] = b"HTTP/1.1 201 Created\r\nX-Lucid-Channel-Proof: AbC\r\nContent-Encoding: gzip\r\nset-cookie: a=1\r\nset-cookie: b=2\r\nDate: Thu, 01 Jan 1970 00:00:00 GMT\r\nContent-Length: 6\r\n\r\n{ \"\x00\xff\n";
    let (engine, mut got) = recorder(REPLY).await;
    let door = door_to(engine.addr).await;
    let body: Vec<u8> = (0..=255).cycle().take(300_000).collect();
    let head = format!(
        "POST /api/x/%2e%2E//a|b?t=a%2Fb&q=%20+{{}}|`^\\&t=2&&empty= HTTP/1.1\r\nHost: {}\r\nX-LUCID-Token: s3cret\r\nx-Many: 1\r\nx-Many: 2\r\nContent-Type: application/json; x=Y\r\nAccept-Encoding: gzip, br\r\nContent-Length: {}\r\n\r\n",
        door.host,
        body.len()
    );
    let mut client = Conn::open(door.addr).await;
    client.send(&head).await;
    client.send(&body).await;
    let (seen_head, seen_body) = soon("the request", got.recv()).await.expect("a request");
    assert_eq!(seen_head, head);
    assert!(seen_body == body, "the request body changed");
    assert_eq!(client.exactly(REPLY.len()).await, REPLY);
}

#[tokio::test]
async fn only_connection_headers_are_left_out() {
    let (engine, mut got) = recorder(
        b"HTTP/1.1 200 OK\r\nConnection: keep-alive\r\nKeep-Alive: timeout=5\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    let door = door_to(engine.addr).await;
    let mut client = Conn::open(door.addr).await;
    let (_, reply, _) = client
        .ask(format!(
            "GET /a HTTP/1.1\r\nHost: {}\r\nConnection: keep-alive, x-lucid-token, Origin\r\nx-lucid-token: 1\r\nOrigin: http://a\r\nUpgrade: websocket\r\nExpect: 100-continue\r\nTE: trailers\r\n\r\n",
            door.host
        ))
        .await;
    let (head, _) = got.recv().await.expect("a request");
    // What the guard has read stays, also when `Connection` names it. The order of different headers means nothing.
    let mut lines: Vec<&str> = head.lines().collect();
    lines.sort_unstable();
    let host = format!("Host: {}", door.host);
    assert_eq!(
        lines,
        [
            "",
            "GET /a HTTP/1.1",
            &host,
            "Origin: http://a",
            "x-lucid-token: 1"
        ]
    );
    assert_eq!(reply, "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
}

#[tokio::test]
async fn bodies_without_a_length_and_replies_without_a_body() {
    let (engine, mut got) = recorder(b"HTTP/1.1 304 Not Modified\r\nETag: \"a\"\r\n\r\n").await;
    let door = door_to(engine.addr).await;
    // Chunked, also on a GET, where a client library would leave the body out.
    for method in ["POST", "GET"] {
        let mut client = Conn::open(door.addr).await;
        let (code, head, _) = client
            .ask(format!(
                "{method} /a HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n3\r\n[1,\r\n2\r\n2]\r\n0\r\n\r\n",
                door.host
            ))
            .await;
        assert_eq!((code, header(&head, "etag")), (304, Some("\"a\"")));
        assert_eq!(got.recv().await.expect("a request").1, b"[1,2]", "{method}");
    }

    // HEAD: the length of the body that a GET would have, and no body.
    let engine = SmallEngine::start(|mut c| async move {
        c.head().await;
        c.send("HTTP/1.1 200 OK\r\nContent-Length: 1234\r\n\r\n")
            .await;
        c.more().await;
    })
    .await;
    let door = door_to(engine.addr).await;
    let mut client = Conn::open(door.addr).await;
    client
        .send(format!(
            "HEAD /a HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            door.host
        ))
        .await;
    let all = String::from_utf8(soon("the end", client.rest_of_it()).await).expect("ASCII");
    assert_eq!(header(&all, "content-length"), Some("1234"));
    assert!(all.ends_with("\r\n\r\n"), "{all}");
}

#[tokio::test]
async fn a_client_connection_serves_many_requests_and_an_old_client_is_served() {
    let (engine, mut got) = recorder(OK.as_bytes()).await;
    let door = door_to(engine.addr).await;
    let mut client = Conn::open(door.addr).await;
    for i in 0..5 {
        assert_eq!(client.ask(get(&door.host, &format!("/{i}"))).await.0, 200);
        assert!(
            got.recv()
                .await
                .expect("a request")
                .0
                .starts_with(&format!("GET /{i} "))
        );
    }
    // HTTP/1.0 on the client's side only.
    let mut old = Conn::open(door.addr).await;
    old.send(format!("GET /old HTTP/1.0\r\nHost: {}\r\n\r\n", door.host))
        .await;
    let all = String::from_utf8(soon("the end", old.rest_of_it()).await).expect("ASCII");
    assert!(
        all.starts_with("HTTP/1.") && all.ends_with("\r\n\r\nok"),
        "{all}"
    );
    let (head, _) = got.recv().await.expect("a request");
    assert!(head.starts_with("GET /old HTTP/1.1\r\n"), "{head}");
}

#[tokio::test]
async fn an_old_client_gets_a_reply_without_chunks() {
    let (engine, _got) =
        recorder(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nok\r\n0\r\n\r\n")
            .await;
    let door = door_to(engine.addr).await;
    let mut old = Conn::open(door.addr).await;
    old.send(format!("GET /old HTTP/1.0\r\nHost: {}\r\n\r\n", door.host))
        .await;
    let all = String::from_utf8(soon("the end", old.rest_of_it()).await).expect("ASCII");
    assert_eq!(header(&all, "transfer-encoding"), None, "{all}");
    assert!(all.ends_with("\r\n\r\nok"), "{all}");
}

#[tokio::test]
async fn as_many_header_lines_pass_as_the_engine_reads() {
    let (engine, mut got) = recorder(OK.as_bytes()).await;
    let door = door_to(engine.addr).await;
    let lines: Vec<String> = (0..150).map(|n| format!("x-{n}: {n}\r\n")).collect();
    let request = format!(
        "GET / HTTP/1.1\r\nHost: {}\r\n{}\r\n",
        door.host,
        lines.concat()
    );
    let (code, _, _) = Conn::open(door.addr).await.ask(&request).await;
    assert_eq!(code, 200);
    assert_eq!(got.recv().await.expect("a request").0, request);
}

#[tokio::test]
async fn a_stream_arrives_line_by_line() {
    let (lines, feed) = mpsc::unbounded_channel::<String>();
    let feed = Arc::new(Mutex::new(feed));
    let engine = SmallEngine::start(move |mut c| {
        let feed = Arc::clone(&feed);
        async move {
            c.head().await;
            c.send("HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\n\r\n").await;
            while let Some(line) = feed.lock().await.recv().await {
                c.send(format!("{:x}\r\n{line}\r\n", line.len())).await;
            }
            c.send("0\r\n\r\n").await;
        }
    })
    .await;
    let door = door_to(engine.addr).await;
    let mut client = Conn::open(door.addr).await;
    client.send(get(&door.host, "/api/chat/attach")).await;
    // The head comes before there is a line, and each line before the next one is written.
    let head = soon("the head", client.head()).await.expect("a head");
    assert_eq!(status(&head), 200);
    for i in 0..50 {
        let line = format!("{{\"type\":\"text\",\"n\":{i}}}\n");
        lines.send(line.clone()).expect("the engine runs");
        let chunk = soon("a line", client.until(b"\n\r\n"))
            .await
            .expect("a line");
        assert_eq!(
            chunk,
            format!("{:x}\r\n{line}\r\n", line.len()).into_bytes()
        );
    }
    drop(lines);
    assert!(soon("the end", client.until(b"0\r\n\r\n")).await.is_some());
}

/// How a client leaves: with a stream open, waiting for an answer, or in the middle of an upload.
#[derive(Clone, Copy, Debug)]
enum Leaves {
    Stream,
    Waiting,
    /// The same with this many bytes behind its request.
    WaitingWithMore(usize),
    Upload,
}

#[tokio::test]
async fn a_client_that_leaves_closes_the_connection_behind_within_a_second() {
    let (ready, mut readies) = mpsc::unbounded_channel();
    let (closed, mut ends) = mpsc::unbounded_channel();
    let mut engine = SmallEngine::start(move |mut c| {
        let (ready, closed) = (ready.clone(), closed.clone());
        async move {
            let head = c.head().await.expect("a request");
            if head.starts_with("GET /stream") {
                c.send("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n")
                    .await;
            }
            let (go, gone) = oneshot::channel::<()>();
            let _ = ready.send(go);
            if head.starts_with("POST") {
                // An engine that is busy and reads nothing until the client is gone.
                let _ = gone.await;
            }
            let got = c.rest_of_it().await;
            let _ = closed.send((Instant::now(), got.len()));
        }
    })
    .await;
    let limits = Limits {
        connections: 8,
        ..Limits::default()
    };
    let door = door(up(engine.addr), OwnerTable::embedded(), limits).await;
    for i in 0..200 {
        let how = [
            Leaves::Stream,
            Leaves::Waiting,
            Leaves::WaitingWithMore(1),
            Leaves::WaitingWithMore(if cfg!(unix) { 50_000 } else { 1 }),
            Leaves::Upload,
        ][i % 5];
        let mut client = Conn::open(door.addr).await;
        match how {
            Leaves::Stream => {
                client.send(get(&door.host, "/stream")).await;
                soon("a line", client.until(b"{}\r\n"))
                    .await
                    .expect("a line");
            }
            Leaves::Waiting => client.send(post(&door.host, "/wait", "{}")).await,
            Leaves::WaitingWithMore(more) => {
                let request = post(&door.host, "/wait", "{}");
                client.send(format!("{request}{}", "G".repeat(more))).await;
            }
            Leaves::Upload => {
                client
                    .send(format!(
                        "POST /up HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: 90000000\r\n\r\n",
                        door.host
                    ))
                    .await;
                // Until every buffer on the way is full.
                let block = vec![b'x'; 1 << 20];
                let full = async {
                    loop {
                        client.send(&block).await;
                    }
                };
                let _: Result<(), _> = tokio::time::timeout(Duration::from_millis(150), full).await;
            }
        }
        let go = soon("the request", readies.recv())
            .await
            .expect("a request");
        let left = Instant::now();
        drop(client);
        drop(go);
        let (at, got) = soon("the close", ends.recv()).await.expect("a close");
        assert!(
            at - left < Duration::from_secs(1),
            "{how:?} took {:?}",
            at - left
        );
        assert!(got < 90_000_000, "a cut upload arrived whole");
    }
    engine.all_closed().await;
    // Nothing is held on this side either: all eight places are free.
    let mut clients = Vec::new();
    for _ in 0..8 {
        let mut client = Conn::open(door.addr).await;
        client.send(get(&door.host, "/stream")).await;
        let head = soon("a head", client.head()).await.expect("a head");
        assert_eq!(status(&head), 200);
        clients.push(client);
    }
}

#[tokio::test]
async fn a_cut_upload_without_a_length_never_looks_whole() {
    let (ended, mut ends) = mpsc::unbounded_channel();
    let engine = SmallEngine::start(move |mut c| {
        let ended = ended.clone();
        async move {
            c.head().await;
            let _ = ended.send(c.rest_of_it().await);
        }
    })
    .await;
    let door = door_to(engine.addr).await;
    for _ in 0..50 {
        let mut client = Conn::open(door.addr).await;
        client
            .send(format!(
                "POST /up HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n[1\r\n",
                door.host
            ))
            .await;
        drop(client);
        let got = soon("the end", ends.recv()).await.expect("an end");
        assert!(
            !got.ends_with(b"0\r\n\r\n"),
            "the engine got a complete body"
        );
    }
}

#[tokio::test]
async fn a_request_whose_client_does_not_wait_still_arrives() {
    let (engine, mut got) = recorder(OK.as_bytes()).await;
    let door = door_to(engine.addr).await;
    let body = "x".repeat(200_000);
    for i in 0..100 {
        let mut client = Conn::open(door.addr).await;
        let (target, body) = (format!("/{i}"), if i % 2 == 0 { "{}" } else { &body });
        client.send(post(&door.host, &target, body)).await;
        drop(client);
        let (head, seen) = soon("the request", got.recv()).await.expect("a request");
        assert!(head.starts_with(&format!("POST {target} ")), "{head}");
        assert_eq!(seen.len(), body.len());
    }
}

/// An engine that is busy and reads nothing until it is told to.
struct Busy {
    _engine: SmallEngine,
    _door: common::Door,
    read_now: oneshot::Sender<()>,
    /// The head, and as much of the body as came.
    got: oneshot::Receiver<(String, usize)>,
}

/// A client that has sent all of a request with `body` bytes to a busy engine, and has left.
async fn left_behind(body: usize) -> Busy {
    let (read_now, may_read) = oneshot::channel::<()>();
    let (tell, got) = oneshot::channel();
    let script = Arc::new(Mutex::new(Some((may_read, tell))));
    let mut engine = SmallEngine::narrow(move |mut c| {
        let script = Arc::clone(&script);
        async move {
            let (may_read, tell) = script.lock().await.take().expect("one request");
            let _ = may_read.await;
            let head = c.head().await.expect("a head");
            while c.rest.len() < body && c.more().await {}
            let _ = tell.send((head, c.rest.len()));
        }
    });
    let door = door_to(engine.addr).await;
    let mut client = Conn::open(door.addr).await;
    let request = post(&door.host, "/late", &"x".repeat(body));
    soon("the upload", client.send(request)).await;
    let taken = engine.open.wait_for(|n| *n == 1);
    soon("the connection", taken)
        .await
        .expect("the engine runs");
    drop(client);
    Busy {
        _engine: engine,
        _door: door,
        read_now,
        got,
    }
}

/// Moves the clock, after a moment of real time in which the system can tell the front door that a client has left.
async fn later(by: Duration) {
    tokio::time::sleep(Duration::from_millis(500)).await;
    tokio::time::pause();
    tokio::time::advance(by).await;
    tokio::time::resume();
    tokio::task::yield_now().await;
}

#[tokio::test]
async fn a_busy_engine_still_gets_what_a_client_left_behind() {
    // One that fits into the buffers of the system. Where those can be measured, also one of which a part stays with the
    // front door.
    #[cfg(target_os = "linux")]
    let sizes = [10_000, SmallEngine::narrow_takes().await + 300_000];
    #[cfg(not(target_os = "linux"))]
    let sizes = [10_000];
    for size in sizes {
        let busy = left_behind(size).await;
        later(Duration::from_secs(25)).await;
        busy.read_now.send(()).expect("the engine waits");
        let (head, got) = soon("the request", busy.got).await.expect("a request");
        assert!(head.starts_with("POST /late "), "{head}");
        assert_eq!(got, size, "the whole body");
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_request_that_the_engine_never_takes_is_given_up() {
    let size = SmallEngine::narrow_takes().await + 300_000;
    let busy = left_behind(size).await;
    later(Duration::from_secs(31)).await;
    busy.read_now.send(()).expect("the engine waits");
    let (_, got) = soon("the end", busy.got).await.expect("a request");
    assert!(got < size, "{got} of {size} bytes: it was not given up");
}

#[tokio::test]
async fn an_engine_may_be_silent_for_an_hour() {
    let (asked, was_asked) = oneshot::channel();
    let (go, may_answer) = oneshot::channel::<()>();
    let script = Arc::new(Mutex::new(Some((asked, may_answer))));
    let engine = SmallEngine::start(move |mut c| {
        let script = Arc::clone(&script);
        async move {
            c.head().await;
            let (asked, may_answer) = script.lock().await.take().expect("one request");
            let _ = asked.send(());
            let _ = may_answer.await;
            c.send(OK).await;
            c.more().await;
        }
    })
    .await;
    let door = door_to(engine.addr).await;
    let mut client = Conn::open(door.addr).await;
    client.send(get(&door.host, "/slow")).await;
    soon("the request", was_asked).await.expect("a request");
    // Every timer the front door may have set runs out here.
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(3600)).await;
    tokio::time::resume();
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    go.send(()).expect("the engine still waits");
    let head = soon("the reply", client.head()).await.expect("a reply");
    assert_eq!(status(&head), 200);
}

#[tokio::test]
async fn foreign_requests_are_refused_and_never_reach_the_engine() {
    let (engine, _got) = recorder(OK.as_bytes()).await;
    let door = door_to(engine.addr).await;
    let port = door.addr.port();
    let json = "Content-Type: application/json\r\n";
    let refused = [
        "GET / HTTP/1.1\r\nHost: evil.example\r\n".to_owned(),
        format!("GET / HTTP/1.1\r\nHost: evil.example:{port}\r\n"),
        // The engine's own port is not the public one.
        format!(
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n",
            engine.addr.port()
        ),
        "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n".to_owned(),
        "GET / HTTP/1.1\r\n".to_owned(),
        format!("GET / HTTP/1.1\r\nHost: localhost:{port}\r\nHost: evil.example\r\n"),
        format!("GET / HTTP/1.1\r\nHost: evil.example\r\nHost: localhost:{port}\r\n"),
        format!(
            "POST / HTTP/1.1\r\nHost: localhost:{port}\r\nOrigin: http://evil.example\r\nOrigin: http://localhost:{port}\r\n{json}"
        ),
        format!(
            "POST / HTTP/1.1\r\nHost: localhost:{port}\r\nOrigin: http://evil.example\r\n{json}"
        ),
        format!(
            "POST / HTTP/1.1\r\nHost: localhost:{port}\r\nOrigin: http://localhost:1\r\n{json}"
        ),
        format!("POST / HTTP/1.1\r\nHost: localhost:{port}\r\nOrigin: null\r\n{json}"),
        format!("POST / HTTP/1.1\r\nHost: localhost:{port}\r\nContent-Type: text/plain\r\n"),
        format!("DELETE / HTTP/1.1\r\nHost: localhost:{port}\r\n"),
    ];
    for head in refused {
        let mut client = Conn::open(door.addr).await;
        let (code, _, body) = client.ask(format!("{head}\r\n")).await;
        assert_eq!(
            (code, body.as_slice()),
            (403, b"forbidden".as_slice()),
            "{head}"
        );
    }
    for target in [
        "GET http://evil.example/",
        "CONNECT /a",
        "CONNECT a.example:1",
    ] {
        let mut client = Conn::open(door.addr).await;
        let head = format!("{target} HTTP/1.1\r\nHost: {}\r\n{json}\r\n", door.host);
        assert_eq!(client.ask(head).await.0, 400, "{target}");
        assert_eq!(soon("the close", client.rest_of_it()).await, b"");
    }
    // A refused client keeps no place.
    let mut client = Conn::open(door.addr).await;
    assert_eq!(client.ask(get("evil.example", "/")).await.0, 403);
    assert_eq!(soon("the close", client.rest_of_it()).await, b"");
    assert_eq!(engine.accepted(), 0);

    for host in [
        format!("localhost:{port}"),
        format!("127.0.0.1:{port}"),
        format!("[::1]:{port}"),
    ] {
        let mut client = Conn::open(door.addr).await;
        let head =
            format!("POST / HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\n{json}\r\n");
        assert_eq!(client.ask(head).await.0, 200, "{host}");
    }
    assert_eq!(engine.accepted(), 3);
}

fn error_of(body: &[u8]) -> (String, String) {
    let v: serde_json::Value = serde_json::from_slice(body).expect("JSON");
    assert_eq!(v["ok"], false, "{v}");
    let text = |k: &str| v[k].as_str().expect("text").to_owned();
    (text("code"), text("error"))
}

#[tokio::test]
async fn an_engine_that_is_down_gives_an_error_with_the_reason() {
    // A port that is taken and has nobody listening.
    let taken = tokio::net::TcpSocket::new_v4().expect("a socket");
    taken.bind(([127, 0, 0, 1], 0).into()).expect("binds");
    let addr = taken.local_addr().expect("bound");
    let door = door_to(addr).await;
    let mut client = Conn::open(door.addr).await;
    let (code, _, body) = client.ask(post(&door.host, "/api/chat", "{}")).await;
    assert_eq!(
        (code, error_of(&body).0.as_str()),
        (503, "engine_unreachable")
    );

    // Known to be down: the port is not even tried.
    let (engine, _got) = recorder(OK.as_bytes()).await;
    door.engine
        .send_replace(EngineState::Down("it ended with code 7".to_owned()));
    let (code, _, body) = client.ask(post(&door.host, "/api/chat", "{}")).await;
    let (id, error) = error_of(&body);
    assert_eq!((code, id.as_str()), (503, "engine_down"));
    assert!(error.contains("it ended with code 7"), "{error}");
    assert_eq!(engine.accepted(), 0);
    // And back, on the same client connection.
    door.engine.send_replace(up(engine.addr));
    assert_eq!(client.ask(get(&door.host, "/")).await.0, 200);
}

/// Says that the engine runs, for as long as anybody asks.
fn it_runs(mut lifeline: Lifeline) {
    tokio::spawn(async move {
        while let Some(yes) = lifeline.asked().await {
            let _ = yes.send(());
        }
    });
}

/// Whoever listens for an engine that has ended gets a connection and nothing else.
#[tokio::test]
async fn nothing_is_sent_once_the_engine_has_ended() {
    let folder = Folder::new();
    let file = folder.0.join("e.sock");
    let (heard, mut listener) = mpsc::unbounded_channel();
    let other = SmallEngine::on_file(&file, move |mut c| {
        let heard = heard.clone();
        async move {
            let _ = heard.send(c.rest_of_it().await);
        }
    });
    let (engine, mut lifeline) = Engine::started(&file, std::process::id(), who());
    let door = door(
        EngineState::Up(engine),
        OwnerTable::embedded(),
        Limits::default(),
    )
    .await;
    let mut client = Conn::open(door.addr).await;
    let asked = client.ask(post(&door.host, "/api/chat?t=token", "{}"));
    let ended = async {
        let question = soon("the question", lifeline.asked()).await;
        // Asked while the connection stands: an answer from before it would prove nothing.
        soon("the connection", async {
            while other.accepted() == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await;
        drop(question);
    };
    let ((code, _, body), ()) = tokio::join!(asked, ended);
    let (id, error) = error_of(&body);
    assert_eq!((code, id.as_str()), (503, "engine_down"));
    assert!(error.contains("it has just ended"), "{error}");
    assert_eq!(soon("the end", listener.recv()).await.expect("an end"), b"");

    // The supervisor is gone altogether.
    drop(lifeline);
    let (code, _, _) = client
        .ask(post(&door.host, "/api/chat?t=token", "{}"))
        .await;
    assert_eq!(code, 503);
    assert_eq!(soon("the end", listener.recv()).await.expect("an end"), b"");
}

/// What an engine does with the requests on one connection, after the front door's question.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Then {
    /// Answers them all.
    Serves,
    /// Closes the connection a moment after each answer without a word about it.
    Leaves,
    /// Says that it closes.
    Closes,
    /// Breaks off at the second one, which it has read.
    BreaksOff,
    /// Works on a request for `/7` for [`BUSY`] and answers nothing on any connection meanwhile.
    IsBusy,
}

/// Far longer than an engine may take for a question in the test below.
const BUSY: Duration = Duration::from_secs(2);

/// An engine that writes down the target of each request, behind a front door, and what it was asked.
async fn keeping(
    then: Then,
    folder: &Folder,
    limits: Limits,
) -> (common::Door, SmallEngine, mpsc::UnboundedReceiver<String>) {
    let file = folder.0.join("e.sock");
    let (seen, got) = mpsc::unbounded_channel();
    let busy = Arc::<Mutex<()>>::default();
    let it = who();
    let me = it.clone();
    let engine = SmallEngine::on_file(&file, move |mut c| {
        let (seen, busy, me) = (seen.clone(), Arc::clone(&busy), me.clone());
        async move {
            drop(busy.lock().await);
            if !prove(&mut c, &me).await {
                return;
            }
            let mut count = 0;
            while let Some(head) = c.head().await {
                c.body(&head).await;
                count += 1;
                let target = head.split(' ').nth(1).expect("a target").to_owned();
                let works = then == Then::IsBusy && target == "/7";
                let turn = busy.lock().await;
                let _ = seen.send(target);
                if then == Then::BreaksOff && count == 2 {
                    return;
                }
                if works {
                    tokio::time::sleep(BUSY).await;
                }
                drop(turn);
                let close = if then == Then::Closes {
                    "Connection: close\r\n"
                } else {
                    ""
                };
                c.send(format!(
                    "HTTP/1.1 200 OK\r\n{close}Content-Length: 2\r\n\r\n{{}}"
                ))
                .await;
                if then == Then::Leaves {
                    // By now the connection rests.
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                if [Then::Leaves, Then::Closes].contains(&then) {
                    return;
                }
            }
        }
    });
    let (state, lifeline) = Engine::started(&file, std::process::id(), it);
    it_runs(lifeline);
    let door = door(EngineState::Up(state), OwnerTable::embedded(), limits).await;
    (door, engine, got)
}

/// All that has arrived so far.
fn arrived(got: &mut mpsc::UnboundedReceiver<String>) -> Vec<String> {
    std::iter::from_fn(|| got.try_recv().ok()).collect()
}

/// Asks for `/<n>` and gives the status of the answer.
async fn ask_for(door: &common::Door, n: usize) -> (u16, String) {
    let mut client = Conn::open(door.addr).await;
    let (code, _, body) = client.ask(post(&door.host, &format!("/{n}"), "{}")).await;
    (code, String::from_utf8(body).expect("UTF-8"))
}

/// One question for each connection and not for each request.
#[tokio::test]
async fn a_connection_to_the_engine_serves_many_requests() {
    let folder = Folder::new();
    let (door, engine, mut got) = keeping(Then::Serves, &folder, Limits::default()).await;
    for n in 0..20 {
        assert_eq!(ask_for(&door, n).await.0, 200);
    }
    let all: Vec<_> = (0..20).map(|n| format!("/{n}")).collect();
    assert_eq!(arrived(&mut got), all);
    assert_eq!(engine.accepted(), 1, "one after the other");
    let three = tokio::join!(ask_for(&door, 1), ask_for(&door, 2), ask_for(&door, 3));
    assert_eq!((three.0.0, three.1.0, three.2.0), (200, 200, 200));
    assert_eq!(arrived(&mut got).len(), 3);
    assert!(engine.accepted() <= 3, "never two on one at a time");

    // The next engine. No connection to this one is used any more.
    let next = Folder::new();
    let (other, _engine, mut others) = keeping(Then::Serves, &next, Limits::default()).await;
    let state = other.engine.borrow().clone();
    door.engine.send_replace(state);
    // It has the other one's port in `Host`, which this engine does not look at.
    assert_eq!(ask_for(&door, 4).await.0, 200);
    assert_eq!(arrived(&mut others), ["/4"]);
    assert_eq!(arrived(&mut got), [""; 0]);
}

/// A kept connection that the engine has closed: every request arrives, on another one, and none twice.
#[tokio::test]
async fn a_connection_that_the_engine_has_closed_costs_no_request() {
    for then in [Then::Leaves, Then::Closes] {
        let folder = Folder::new();
        let (door, mut engine, mut got) = keeping(then, &folder, Limits::default()).await;
        for n in 0..10 {
            assert_eq!(ask_for(&door, n).await.0, 200, "{then:?}");
            engine.all_closed().await;
        }
        let all: Vec<_> = (0..10).map(|n| format!("/{n}")).collect();
        assert_eq!(arrived(&mut got), all, "{then:?}");
        assert_eq!(engine.accepted(), 10, "{then:?}");
    }
}

/// It may have arrived, so it is not sent again.
#[tokio::test]
async fn a_request_on_a_kept_connection_that_breaks_is_not_sent_again() {
    let folder = Folder::new();
    let (door, engine, mut got) = keeping(Then::BreaksOff, &folder, Limits::default()).await;
    assert_eq!(ask_for(&door, 0).await.0, 200);
    let (code, body) = ask_for(&door, 1).await;
    assert_eq!(code, 502, "{body}");
    assert_eq!(engine.accepted(), 1);
    assert_eq!(ask_for(&door, 2).await.0, 200, "on a new one");
    assert_eq!(arrived(&mut got), ["/0", "/1", "/2"]);
}

/// An engine that works on one request and answers nobody meanwhile. What waits on a proven connection gets its answer,
/// however long that takes. What needs a new one is told after the limit for the question that it has not gone out.
#[tokio::test]
async fn an_engine_that_is_busy_for_long_answers_what_waits() {
    let folder = Folder::new();
    let limits = Limits {
        proof_wait: Duration::from_millis(300),
        ..Limits::default()
    };
    let (door, engine, mut got) = keeping(Then::IsBusy, &folder, limits).await;
    soon("two kept connections", async {
        while engine.accepted() < 2 {
            tokio::join!(ask_for(&door, 0), ask_for(&door, 1));
        }
    })
    .await;
    arrived(&mut got);
    let began = Instant::now();
    let beside = async {
        // By now the engine works on the first one.
        assert_eq!(got.recv().await.as_deref(), Some("/7"));
        tokio::join!(ask_for(&door, 8), async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let answer = ask_for(&door, 9).await;
            (answer, began.elapsed())
        })
    };
    let all = async { tokio::join!(ask_for(&door, 7), beside) };
    let (busy, (kept, (new, after))) = soon("the answers", all).await;
    assert_eq!(busy.0, 200, "{}", busy.1);
    assert_eq!(kept.0, 200, "{}", kept.1);
    assert!(began.elapsed() >= BUSY);
    assert_eq!(new.0, 503, "{}", new.1);
    assert!(after < BUSY, "{after:?}");
    assert_eq!(ask_for(&door, 10).await.0, 200);
    assert_eq!(arrived(&mut got), ["/8", "/10"], "each once, and /9 never");
}

/// One that takes the connection and the question and stands still. The request has not gone out, and nothing waits on.
#[tokio::test]
async fn an_engine_that_does_not_say_who_it_is_is_given_up() {
    let folder = Folder::new();
    let file = folder.0.join("e.sock");
    let (heard, mut got) = mpsc::unbounded_channel();
    let mut engine = SmallEngine::on_file(&file, move |mut c| {
        let heard = heard.clone();
        async move {
            c.head().await.expect("the question");
            let _ = heard.send(c.rest_of_it().await);
        }
    });
    let (state, lifeline) = Engine::started(&file, std::process::id(), who());
    it_runs(lifeline);
    let limits = Limits {
        proof_wait: Duration::from_millis(300),
        ..Limits::default()
    };
    let door = door(EngineState::Up(state), OwnerTable::embedded(), limits).await;
    let mut client = Conn::open(door.addr).await;
    let (code, _, body) = client.ask(post(&door.host, "/a?t=token", "{}")).await;
    let (id, error) = error_of(&body);
    assert_eq!((code, id.as_str()), (503, "engine_unreachable"));
    assert!(error.contains("who it is within 0.3 s"), "{error}");
    let more = soon("the end", got.recv()).await.expect("one");
    assert_eq!(more, b"", "nothing after the question");
    engine.all_closed().await;
}

/// The system says which process is at the other end of each connection.
#[tokio::test]
async fn a_request_goes_only_to_the_process_that_was_started() {
    let own = std::process::id();
    for (pid, passes) in [(own, true), (own + 1, false)] {
        let folder = Folder::new();
        let file = folder.0.join("e.sock");
        let (seen, mut got) = mpsc::unbounded_channel();
        let it = who();
        let me = it.clone();
        let _engine = SmallEngine::on_file(&file, move |mut c| {
            let (seen, me) = (seen.clone(), me.clone());
            async move {
                let head = if prove(&mut c, &me).await {
                    c.head().await
                } else {
                    None
                };
                if head.is_some() {
                    c.send(OK).await;
                }
                let _ = seen.send(head);
            }
        });
        let (engine, lifeline) = Engine::started(&file, pid, it);
        it_runs(lifeline);
        let door = door(
            EngineState::Up(engine),
            OwnerTable::embedded(),
            Limits::default(),
        )
        .await;
        let mut client = Conn::open(door.addr).await;
        let request = get(&door.host, "/a?t=token");
        let (code, _, body) = client.ask(&request).await;
        assert_eq!(code, if passes { 200 } else { 503 }, "{passes}");
        if !passes {
            let error = error_of(&body).1;
            assert!(error.contains("not the engine that was started"), "{error}");
        }
        let head = soon("the connection", got.recv()).await.expect("one");
        assert_eq!(head, passes.then_some(request), "{passes}");
    }
}

/// A request follows the right answer to the front door's question, on every connection, and nothing else.
#[tokio::test]
async fn a_request_goes_only_to_an_engine_that_proves_itself() {
    #[derive(Clone, Copy, Debug)]
    enum Says {
        NoProof,
        WrongSecret,
        OldAnswer,
        Nothing,
    }
    for says in [
        Says::NoProof,
        Says::WrongSecret,
        Says::OldAnswer,
        Says::Nothing,
    ] {
        let folder = Folder::new();
        let file = folder.0.join("e.sock");
        let (heard, mut got) = mpsc::unbounded_channel();
        let it = who();
        let old = it.secret.as_ref().expect("a secret").answer("0f");
        let other = SmallEngine::on_file(&file, move |mut c| {
            let (heard, old) = (heard.clone(), old.clone());
            async move {
                match says {
                    Says::WrongSecret => {
                        prove(&mut c, &who()).await;
                    }
                    Says::NoProof | Says::OldAnswer => {
                        c.head().await;
                        let proof = matches!(says, Says::OldAnswer).then_some(old);
                        let body = serde_json::json!({ "ok": true, "nonce": "n", "proof": proof });
                        let body = body.to_string();
                        c.send(format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                            body.len()
                        ))
                        .await;
                    }
                    Says::Nothing => {
                        c.head().await;
                        let _ = heard.send(Vec::new());
                        return;
                    }
                }
                let _ = heard.send(c.rest_of_it().await);
            }
        });
        let (engine, lifeline) = Engine::started(&file, std::process::id(), it);
        it_runs(lifeline);
        let door = door(
            EngineState::Up(engine),
            OwnerTable::embedded(),
            Limits::default(),
        )
        .await;
        for n in 1..=3 {
            let mut client = Conn::open(door.addr).await;
            let request = post(&door.host, "/a?t=token", "{}");
            let (code, _, body) = client.ask(&request).await;
            let (id, _) = error_of(&body);
            assert_eq!((code, id.as_str()), (503, "engine_down"), "{says:?}");
            let more = soon("the end", got.recv()).await.expect("one");
            assert_eq!(more, b"", "{says:?}: nothing after the question");
            assert_eq!(other.accepted(), n, "{says:?}");
        }
    }
}

/// Only the front door asks for the proof: a client's own question goes on without it.
#[tokio::test]
async fn a_client_cannot_ask_for_the_proof() {
    let (engine, mut got) = recorder(OK.as_bytes()).await;
    let door = door_to(engine.addr).await;
    let request = format!(
        "GET /api/health HTTP/1.1\r\nHost: {}\r\nX-Lucid-Challenge: {}\r\nX-A: 1\r\n\r\n",
        door.host,
        "0f".repeat(32)
    );
    assert_eq!(Conn::open(door.addr).await.ask(request).await.0, 200);
    let (head, _) = got.recv().await.expect("a request");
    assert!(!head.to_lowercase().contains("challenge"), "{head}");
    assert!(head.contains("X-A: 1"), "{head}");
}

/// An engine whose queue is full, on a socket file: refused at once, tried again or waited for, that is up to the system.
/// Nothing else may stand still, and the end of the wait is ours.
#[tokio::test]
async fn an_engine_with_a_full_queue_holds_up_nothing_else() {
    use socket2::{Domain, SockAddr, Socket, Type};
    let folder = Folder::new();
    let file = folder.0.join("e.sock");
    let address = SockAddr::unix(&file).expect("a path");
    let engine = Socket::new(Domain::UNIX, Type::STREAM, None).expect("a socket");
    engine.bind(&address).expect("binds");
    engine.listen(1).expect("listens");
    // Until the system takes no more. Where a connect waits, its thread is left behind.
    let (tried, queue) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for _ in 0..200 {
            let client = Socket::new(Domain::UNIX, Type::STREAM, None).expect("a socket");
            #[cfg(unix)]
            client.set_nonblocking(true).expect("a socket");
            let done = client.connect(&address).map(|()| client);
            if tried.send(done).is_err() {
                return;
            }
        }
    });
    let mut queued = Vec::new();
    while let Ok(Ok(client)) = queue.recv_timeout(Duration::from_secs(1)) {
        queued.push(client);
    }
    println!("{} connections in the queue", queued.len());
    assert!(queued.len() < 200, "the queue does not fill up");

    let (state, lifeline) = Engine::started(&file, std::process::id(), who());
    it_runs(lifeline);
    let limits = Limits {
        connect_wait: Duration::from_secs(1),
        ..Limits::default()
    };
    let door = door(EngineState::Up(state), OwnerTable::embedded(), limits).await;
    let mut clients = Vec::new();
    for _ in 0..4 {
        let mut client = Conn::open(door.addr).await;
        client.send(get(&door.host, "/")).await;
        clients.push(client);
    }
    let began = Instant::now();
    // Every task of this test runs on this one thread: it would not come back here.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        began.elapsed() < Duration::from_millis(900),
        "it stood still"
    );
    for mut client in clients {
        let head = soon("a reply", client.head()).await.expect("a reply");
        assert_eq!(status(&head), 503, "{head}");
        let body = client.body(&head).await;
        let error = error_of(&body).1;
        assert!(error.contains("no connection within 1 s"), "{error}");
    }
    assert!(began.elapsed() < Duration::from_secs(10), "not one by one");
}

/// macOS may refuse a connection to a socket file whose queue is full, as if nobody listened there. The engine still
/// runs, so the front door tries again.
#[tokio::test]
async fn an_engine_that_refuses_for_a_moment_is_tried_again() {
    use socket2::{Domain, SockAddr, Socket, Type};
    let folder = Folder::new();
    let file = folder.0.join("e.sock");
    // Bound and not listening: refused on every system.
    let deaf = Socket::new(Domain::UNIX, Type::STREAM, None).expect("a socket");
    deaf.bind(&SockAddr::unix(&file).expect("a path"))
        .expect("binds");
    let it = who();
    let (engine, lifeline) = Engine::started(&file, std::process::id(), it.clone());
    it_runs(lifeline);
    let door = door(
        EngineState::Up(engine),
        OwnerTable::embedded(),
        Limits::default(),
    )
    .await;
    let mut client = Conn::open(door.addr).await;
    let asked = client.ask(get(&door.host, "/"));
    let listens = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        drop(deaf);
        std::fs::remove_file(&file).expect("it is there");
        SmallEngine::on_file(&file, move |mut c| {
            let it = it.clone();
            async move {
                if prove(&mut c, &it).await && c.head().await.is_some() {
                    c.send(OK).await;
                }
            }
        })
    };
    let ((code, _, _), _engine) = tokio::join!(asked, listens);
    assert_eq!(code, 200);
}

/// An upload that brings nothing for [`Limits::body_wait`] is ended. One that only pauses arrives.
#[tokio::test]
async fn an_upload_that_stands_still_is_ended() {
    let (engine, mut got) = recorder(OK.as_bytes()).await;
    let limits = Limits {
        connections: 1,
        body_wait: Duration::from_millis(600),
        ..Limits::default()
    };
    let door = door(up(engine.addr), OwnerTable::embedded(), limits).await;
    let whole = post(&door.host, "/api/a", "1234567890");
    let (start, rest) = whole.split_at(whole.len() - 9);

    let mut client = Conn::open(door.addr).await;
    client.send(start).await;
    let head = soon("a reply", client.head()).await.expect("a reply");
    let body = client.body(&head).await;
    assert_eq!(
        (status(&head), error_of(&body).0.as_str()),
        (408, "upload_stalled")
    );
    assert_eq!(soon("the close", client.rest_of_it()).await, b"");
    assert!(got.try_recv().is_err(), "it never looks whole");

    // Longer in all than the longest pause.
    soon("the free place", async {
        loop {
            let mut client = Conn::open(door.addr).await;
            client.send(start).await;
            for byte in rest.as_bytes() {
                tokio::time::sleep(Duration::from_millis(100)).await;
                // Refused while the first one's place is still taken.
                if client.stream.try_write(&[*byte]).is_err() {
                    break;
                }
            }
            let Some(head) = client.head().await else {
                continue;
            };
            if status(&head) == 200 {
                return;
            }
        }
    })
    .await;
    assert_eq!(got.recv().await.expect("a request").1, b"1234567890");
    // A pause of 66 s is known to happen (`tests/real_engine.ts`).
    assert!(Limits::default().body_wait > Duration::from_secs(66));
}

/// A system closes the files of a process before it reports the end, so a connection can fail before the supervisor
/// knows why. The client gets the supervisor's reason all the same.
#[tokio::test]
async fn a_refused_connection_gives_the_reason_for_the_engines_end() {
    let folder = Folder::new();
    // Nobody listens there any more.
    let (engine, lifeline) = Engine::started(&folder.0.join("e.sock"), std::process::id(), who());
    it_runs(lifeline);
    let door = door(
        EngineState::Up(engine),
        OwnerTable::embedded(),
        Limits::default(),
    )
    .await;
    let mut client = Conn::open(door.addr).await;
    let asked = client.ask(get(&door.host, "/"));
    let told = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        door.engine
            .send_replace(EngineState::Down("it ended with code 7".to_owned()));
    };
    let ((code, _, body), ()) = tokio::join!(asked, told);
    let (id, error) = error_of(&body);
    assert_eq!((code, id.as_str()), (503, "engine_down"));
    assert!(error.contains("it ended with code 7"), "{error}");
}

/// What the two engines tell each other is not for the port the app knows, however its path is written.
#[tokio::test]
async fn internal_routes_are_refused() {
    let (engine, _got) = recorder(OK.as_bytes()).await;
    let door = door_to(engine.addr).await;
    for target in [
        "/internal/settings/change",
        "/internal/settings/change?x=1",
        "/internal/",
        "/internal",
        "/api/../internal/settings/change",
        "/api/%2e%2e/internal/settings/change",
        r"/internal\settings\change",
        "//internal/settings/change",
        "///internal",
        r"/\internal/settings/change",
        "/api/..//internal/settings/change",
    ] {
        let mut client = Conn::open(door.addr).await;
        let (code, _, body) = client.ask(post(&door.host, target, "{}")).await;
        assert_eq!(
            (code, body.as_slice()),
            (403, b"forbidden".as_slice()),
            "{target}"
        );
    }
    assert_eq!(engine.accepted(), 0);
    let mut client = Conn::open(door.addr).await;
    let (code, _, _) = client.ask(get(&door.host, "/internals")).await;
    assert_eq!(code, 200, "another path");
}

/// The client leaves while the supervisor is still asked whether the engine runs. Its request has not gone out then,
/// and must.
#[tokio::test]
async fn a_request_arrives_when_its_client_leaves_during_the_question() {
    let folder = Folder::new();
    let file = folder.0.join("e.sock");
    let (seen, mut heads) = mpsc::unbounded_channel();
    let it = who();
    let me = it.clone();
    let _engine = SmallEngine::on_file(&file, move |mut c| {
        let (seen, me) = (seen.clone(), me.clone());
        async move {
            prove(&mut c, &me).await;
            let _ = seen.send(c.head().await);
        }
    });
    let (state, mut lifeline) = Engine::started(&file, std::process::id(), it);
    let door = door(
        EngineState::Up(state),
        OwnerTable::embedded(),
        Limits::default(),
    )
    .await;
    for request in [get(&door.host, "/a"), post(&door.host, "/a", "{}")] {
        let mut client = Conn::open(door.addr).await;
        client.send(&request).await;
        let yes = soon("the question", lifeline.asked()).await.expect("one");
        drop(client);
        later(Duration::from_secs(1)).await;
        yes.send(()).expect("the request waits");
        let head = soon("the request", heads.recv()).await.expect("an end");
        let head = head.expect("the request itself, not the end of the connection");
        assert!(request.starts_with(&head), "{head}");
    }
}

#[tokio::test]
async fn a_request_is_never_sent_twice() {
    // The engine ends the connection before the request is read, after it, and in the middle of its reply head.
    for stage in 0..3 {
        let engine = SmallEngine::start(move |mut c| async move {
            if stage > 0 {
                c.head().await;
            }
            if stage > 1 {
                c.send("HTTP/1.1 200 O").await;
            }
        })
        .await;
        let door = door_to(engine.addr).await;
        let mut client = Conn::open(door.addr).await;
        for n in 1..=3 {
            let (code, _, body) = client.ask(post(&door.host, "/api/chat", "{}")).await;
            assert_eq!(
                (code, error_of(&body).0.as_str()),
                (502, "engine_no_answer")
            );
            assert_eq!(engine.accepted(), n, "stage {stage}");
        }
    }
}

#[tokio::test]
async fn a_reply_that_breaks_off_does_not_look_whole() {
    let engine = SmallEngine::start(|mut c| async move {
        c.head().await;
        c.send("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n")
            .await;
    })
    .await;
    let door = door_to(engine.addr).await;
    let mut client = Conn::open(door.addr).await;
    client.send(get(&door.host, "/stream")).await;
    let all = soon("the end", client.rest_of_it()).await;
    assert!(!all.ends_with(b"0\r\n\r\n"));
    assert_eq!(engine.accepted(), 1);
}

#[tokio::test]
async fn bodies_and_heads_have_a_size_limit() {
    let (engine, mut got) = recorder(OK.as_bytes()).await;
    let limits = Limits {
        body: 10,
        header_bytes: 1024,
        ..Limits::default()
    };
    let door = door(up(engine.addr), OwnerTable::embedded(), limits).await;
    let ask = async |request: String| Conn::open(door.addr).await.ask(request).await;
    let chunked = |body: &str| {
        format!(
            "POST / HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n{body}",
            door.host
        )
    };

    let (code, _, body) = ask(post(&door.host, "/", "12345678901")).await;
    assert_eq!((code, error_of(&body).0.as_str()), (413, "body_too_large"));
    assert_eq!(
        engine.accepted(),
        0,
        "a length past the limit is refused at once"
    );

    assert_eq!(ask(post(&door.host, "/", "1234567890")).await.0, 200);
    assert_eq!(got.recv().await.expect("a request").1, b"1234567890");
    assert_eq!(ask(chunked("a\r\n1234567890\r\n0\r\n\r\n")).await.0, 200);
    assert_eq!(got.recv().await.expect("a request").1, b"1234567890");

    let (code, _, body) = ask(chunked("6\r\n123456\r\n5\r\n78901\r\n0\r\n\r\n")).await;
    assert_eq!((code, error_of(&body).0.as_str()), (413, "body_too_large"));

    let long = format!("/{}", "a".repeat(2000));
    let mut client = Conn::open(door.addr).await;
    client.send(get(&door.host, &long)).await;
    let head = soon("a reply", client.head()).await.expect("a reply");
    assert!([414, 431].contains(&status(&head)), "{head}");
    assert!(got.try_recv().is_err(), "neither reached the engine whole");
}

#[tokio::test]
async fn one_connection_too_many_is_told_so() {
    let (engine, _got) = recorder(OK.as_bytes()).await;
    let limits = Limits {
        connections: 2,
        ..Limits::default()
    };
    let door = door(up(engine.addr), OwnerTable::embedded(), limits).await;
    let (mut a, mut b) = (Conn::open(door.addr).await, Conn::open(door.addr).await);
    assert_eq!(a.ask(get(&door.host, "/")).await.0, 200);
    assert_eq!(b.ask(get(&door.host, "/")).await.0, 200);
    let mut c = Conn::open(door.addr).await;
    let (code, _, body) = c.ask(get(&door.host, "/")).await;
    assert_eq!(
        (code, error_of(&body).0.as_str()),
        (503, "too_many_connections")
    );
    assert_eq!(soon("the close", c.rest_of_it()).await, b"");
    assert_eq!(engine.accepted(), 2);
    // A place that is given back can be used again.
    drop(a);
    soon("a free place", async {
        while Conn::open(door.addr)
            .await
            .ask(get(&door.host, "/"))
            .await
            .0
            != 200
        {
            tokio::time::sleep(common::AGAIN).await;
        }
    })
    .await;
}

#[tokio::test]
async fn a_connection_that_sends_no_request_is_closed() {
    let (engine, _got) = recorder(OK.as_bytes()).await;
    let short = Duration::from_millis(50);
    let limits = Limits {
        first_head_wait: short,
        ..Limits::default()
    };
    let first = door(up(engine.addr), OwnerTable::embedded(), limits).await;
    for start in ["", "GET / HTTP/1.1\r\nHo"] {
        let mut client = Conn::open(first.addr).await;
        client.send(start).await;
        soon("the close", client.rest_of_it()).await;
    }

    let limits = Limits {
        header_wait: short,
        ..Limits::default()
    };
    let next = door(up(engine.addr), OwnerTable::embedded(), limits).await;
    let mut client = Conn::open(next.addr).await;
    assert_eq!(client.ask(get(&next.host, "/")).await.0, 200);
    soon("the close", client.rest_of_it()).await;
    // Longer than the engine's own 60 s, so that the engine's rule is the one that counts.
    assert!(Limits::default().header_wait > Duration::from_secs(60));
}

#[tokio::test]
async fn after_its_first_request_a_connection_may_rest() {
    let (engine, _got) = recorder(OK.as_bytes()).await;
    let door = door_to(engine.addr).await;
    let mut client = Conn::open(door.addr).await;
    assert_eq!(client.ask(get(&door.host, "/")).await.0, 200);
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(60)).await;
    tokio::time::resume();
    assert_eq!(client.ask(get(&door.host, "/")).await.0, 200);
}

#[tokio::test]
async fn the_answers_past_the_connection_limit_are_limited_too() {
    let (engine, _got) = recorder(OK.as_bytes()).await;
    let limits = Limits {
        connections: 1,
        ..Limits::default()
    };
    let door = door(up(engine.addr), OwnerTable::embedded(), limits).await;
    let mut held = Vec::new();
    for _ in 0..33 {
        held.push(Conn::open(door.addr).await);
    }
    let mut last = Conn::open(door.addr).await;
    assert_eq!(soon("the close", last.rest_of_it()).await, b"");
    let (code, _, _) = held[32].ask(get(&door.host, "/")).await;
    assert_eq!(code, 503, "the one before it is still told why");
}

#[test]
fn the_connection_limit_fits_the_files_a_process_may_open() {
    let full = Limits::default();
    assert_eq!(Limits::for_files(full.files()), full);
    assert_eq!(Limits::for_files(u64::MAX), full);
    for files in [200, 256, 1024] {
        let limits = Limits::for_files(files);
        assert!(
            limits.connections > 1 && limits.files() <= files,
            "{files}: {limits:?}"
        );
    }
    assert_eq!(Limits::for_files(0).connections, 1);
}

/// Linux drops connection attempts once a listener's queue is full, which is an engine that hangs.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn an_engine_that_takes_no_connection_is_given_up() {
    let socket = tokio::net::TcpSocket::new_v4().expect("a socket");
    socket.bind(([127, 0, 0, 1], 0).into()).expect("binds");
    let listener = socket.listen(1).expect("listens");
    let addr = listener.local_addr().expect("bound");
    let mut queued = Vec::new();
    loop {
        let more = common::connect(addr);
        match tokio::time::timeout(Duration::from_millis(200), more).await {
            Ok(Ok(c)) => queued.push(c),
            _ => break,
        }
        assert!(queued.len() < 50, "the queue does not fill up");
    }
    let limits = Limits {
        connect_wait: Duration::from_millis(100),
        ..Limits::default()
    };
    let door = door(up(addr), OwnerTable::embedded(), limits).await;
    let mut client = Conn::open(door.addr).await;
    let (code, _, body) = client.ask(get(&door.host, "/")).await;
    let (id, error) = error_of(&body);
    assert_eq!((code, id.as_str()), (503, "engine_unreachable"));
    assert!(error.contains("no connection within 0.1 s"), "{error}");
}

#[tokio::test]
async fn a_route_of_the_rust_engine_is_not_passed_on() {
    let (engine, _got) = recorder(OK.as_bytes()).await;
    let owners = OwnerTable::from_json(
        r#"{ "version": 1, "groups": [
            { "name": "g", "step": 0, "owner": "rust", "routes": ["GET /guides/**"], "files": [] }] }"#,
    )
    .expect("a table");
    let door = door(up(engine.addr), owners, Limits::default()).await;
    let mut client = Conn::open(door.addr).await;
    // To the engine all of these are the same path.
    for target in [
        "/guides/a?x=1",
        "/x/../guides/a",
        "/x/%2e%2E/guides/a",
        "/./guides/a",
        r"/guides\a",
        r"/x\..\guides/a",
    ] {
        let (code, _, body) = client.ask(get(&door.host, target)).await;
        let code_name = error_of(&body).0;
        assert_eq!(
            (code, code_name.as_str()),
            (501, "route_not_served"),
            "{target}"
        );
    }
    assert_eq!(engine.accepted(), 0);
    assert_eq!(client.ask(get(&door.host, "/other")).await.0, 200);
}

/// The engine decides on a token, so the same request must reach it. Every route of the engine's sources that the
/// table leaves to it, with every way a token travels.
#[tokio::test]
async fn every_kind_of_token_reaches_every_route_unchanged() {
    let (engine, mut got) = recorder(OK.as_bytes()).await;
    // Every group with the TypeScript engine, so that every route is passed on.
    let text =
        std::fs::read_to_string(repo().join("docs/parity/engine-owners.json")).expect("the table");
    let mut table: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    for group in table["groups"].as_array_mut().expect("groups") {
        group["owner"] = "typescript".into();
    }
    let owners = OwnerTable::from_json(&table.to_string()).expect("a table");
    let door = door(up(engine.addr), owners, Limits::default()).await;
    let routes = api_routes();
    assert!(routes.len() > 500, "only {} routes found", routes.len());
    let lane =
        "x-lucid-channel-nonce: 00\r\nx-lucid-channel-time: 1\r\nx-lucid-channel-mac: ff\r\n";
    let json = "Content-Type: application/json\r\nContent-Length: 2\r\n";
    let mut client = Conn::open(door.addr).await;
    // Every way at once on every route, and each way alone on some: a connection to the engine each.
    let ways = [
        ("", String::new()),
        ("", "x-lucid-token: UiToken\r\n".to_owned()),
        ("?t=AgentToken&target=lane-1", String::new()),
        ("", "x-lucid-token: controller.Token_-\r\n".to_owned()),
        ("?target=lane-1", lane.to_owned()),
    ];
    let all = (
        "?t=AgentToken&target=lane-1",
        format!("x-lucid-token: UiToken\r\n{lane}"),
    );
    let on_all = routes.iter().map(|r| (r, &all));
    let on_some = routes.iter().step_by(50);
    let on_some = on_some.flat_map(|r| ways.iter().map(move |w| (r, w)));
    for (route, (query, headers)) in on_all.chain(on_some) {
        for (method, extra, body) in [("GET", "", ""), ("POST", json, "{}")] {
            let request = format!(
                "{method} {route}{query} HTTP/1.1\r\nHost: {}\r\n{headers}{extra}\r\n",
                door.host
            );
            let (code, _, _) = client.ask(format!("{request}{body}")).await;
            let (head, seen) = got.recv().await.expect("a request");
            assert_eq!((code, head, seen), (200, request, body.as_bytes().to_vec()));
        }
    }
}
