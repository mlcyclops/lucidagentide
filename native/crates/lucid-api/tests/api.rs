// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The client against an in-process fake engine. The stream cases port `desktop/renderer/ndjson_stream.test.ts`.

mod support;

use std::time::{Duration, Instant};

use lucid_api::stream_end::STREAM_DROPPED_NOTICE;
use lucid_api::{
    ApiError, CancellationToken, Chat, ChatEvent, Client, ConnectionState, SendPrompt,
    SettingsUpdate, StreamOptions, UserRole,
};
use serde_json::{Value, json};
use support::{Reply, Server, Step};

const TOKEN: &str = "t0k3n";

fn tok(s: &str) -> ChatEvent {
    ChatEvent::Token(s.to_owned())
}

fn line(v: Value) -> Step {
    Step::Line(v)
}

fn client(s: &Server) -> Client {
    Client::new(s.port, TOKEN).expect("client")
}

/// Long enough for a loaded CI runner to answer a loopback POST; 300 ms was not (Windows and macOS failures).
const DEADLINE: Duration = Duration::from_secs(2);

fn fast<'a>() -> StreamOptions<'a> {
    StreamOptions::new()
        .reattach_delay(Duration::from_millis(10))
        .connection_timeout(DEADLINE)
}

async fn run(
    c: &Client,
    path: &str,
    stop: &CancellationToken,
    opts: &StreamOptions<'_>,
) -> (Vec<ChatEvent>, Result<(), ApiError>) {
    let mut events = Vec::new();
    let r = c
        .stream_ndjson(
            path,
            &json!({ "text": "hi" }),
            |e| events.push(e),
            stop,
            opts,
        )
        .await;
    (events, r)
}

fn texts(events: &[ChatEvent]) -> String {
    events
        .iter()
        .filter_map(|e| {
            if let ChatEvent::Token(t) = e {
                Some(t.as_str())
            } else {
                None
            }
        })
        .collect()
}

fn dones(events: &[ChatEvent]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, ChatEvent::Done { .. }))
        .count()
}

static NO_BODY: fn() -> Value = || json!({});

#[test]
fn fake_guard_matches_the_typescript_golden_cases() {
    let f: Value = serde_json::from_str(include_str!(
        "../../../fixtures/lucid-api/origin_guard.json"
    ))
    .expect("fixture");
    let port = u16::try_from(f["port"].as_u64().expect("port")).expect("port fits");
    let cases = f["cases"].as_array().expect("cases");
    assert!(cases.len() > 1000);
    for c in cases {
        let s = |k: &str| c[k].as_str();
        let got = support::allowed(
            s("method").expect("method"),
            s("host"),
            s("origin"),
            s("contentType"),
            port,
        );
        assert_eq!(got, c["allowed"] == true, "{c}");
    }
}

#[tokio::test]
async fn every_request_carries_the_token_and_passes_the_origin_guard() {
    let s =
        Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": { "resolved": true } })))
            .await;
    let c = client(&s);
    let chat = Chat::new(c.clone());
    let _ = c.session_health().await;
    let r = chat.respond_permission("p1", None).await.expect("answered");
    assert_eq!(r.map(|r| r.resolved), Some(true));
    let seen = s.seen.lock().expect("log").clone();
    assert_eq!(seen.len(), 2);
    for r in &seen {
        assert!(r.allowed, "guard refused {r:?}");
        assert_eq!(
            r.headers.get("x-lucid-token").map(String::as_str),
            Some(TOKEN)
        );
    }
    assert_eq!(
        (seen[0].method.as_str(), seen[1].method.as_str()),
        ("GET", "POST")
    );
    assert_eq!(seen[1].body, json!({ "id": "p1", "optionId": null }));
}

#[tokio::test]
async fn an_empty_token_sends_no_header() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": null }))).await;
    let c = Client::new(s.port, "").expect("client");
    assert_eq!(c.session_health().await.expect("answered"), None);
    assert!(
        !s.seen.lock().expect("log")[0]
            .headers
            .contains_key("x-lucid-token")
    );
}

#[tokio::test]
async fn settings_read_ignores_unknown_fields_and_update_sends_only_set_fields() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": { "username": "a", "email": "", "role": "astronaut", "tourSeen": true, "govconCui": null, "theme": "", "whatsNewSeen": null, "brandNew": [1],
            "attribution": { "identity": "h", "source": "workstation", "email": "", "workstation": "h", "decided": true, "managed": false, "orgName": "", "requireEmail": false, "allowSkip": true, "allowedDomains": [] } } }))
    })
    .await;
    let c = client(&s);
    let got = c.settings().await.expect("answered").expect("data");
    assert_eq!(got.role, Some(UserRole::Unknown));
    assert!(got.tour_seen);
    let mut u = SettingsUpdate::new();
    u.role = Some(UserRole::LucidAgent);
    u.skip = true;
    c.update_settings(&u).await.expect("answered");
    assert_eq!(
        s.bodies("/api/settings")[1],
        json!({ "role": "lucid-agent", "skip": true })
    );
}

#[tokio::test]
async fn engine_health_reads_the_nonce_and_status_errors_keep_the_engine_words() {
    let s = Server::start(|r| match r.path.as_str() {
        "/api/health" => Reply::Json(200, json!({ "ok": true, "nonce": "n1" })),
        _ => Reply::Json(409, json!({ "ok": false, "error": "gone" })),
    })
    .await;
    let c = client(&s);
    assert_eq!(
        c.engine_health().await.expect("health").nonce.as_deref(),
        Some("n1")
    );
    let err = Chat::new(c).cancel().await.expect_err("409");
    assert!(
        matches!(&err, ApiError::Status { status: 409, error: Some(e) } if e == "gone"),
        "{err:?}"
    );
}

#[tokio::test]
async fn chat_status_is_none_without_a_turn_and_rejects_a_malformed_one() {
    let s = Server::start(|_| Reply::Json(200, json!({ "data": null }))).await;
    assert_eq!(Chat::new(client(&s)).status().await.expect("status"), None);
    let s = Server::start(|_| Reply::Json(200, json!({ "data": { "turnId": 5 } }))).await;
    assert!(matches!(
        Chat::new(client(&s)).status().await,
        Err(ApiError::Decode(_))
    ));
}

#[tokio::test]
async fn a_dropped_stream_re_adopts_the_running_turn_and_finishes_with_the_reconciling_done() {
    let s = Server::start(|r| match r.path.as_str() {
        "/chat" => Reply::Stream(vec![
            line(json!({ "type": "token", "text": "early " })),
            line(json!({ "type": "token", "text": "tokens" })),
            Step::Die,
        ]),
        _ => Reply::Stream(vec![
            line(json!({ "type": "token", "text": "late tokens" })),
            line(json!({ "type": "done", "text": "early tokens late tokens" })),
        ]),
    })
    .await;
    let (events, r) = run(
        &client(&s),
        "/chat",
        &CancellationToken::new(),
        &fast().reattach("/attach", &NO_BODY),
    )
    .await;
    r.expect("ok");
    let text = texts(&events);
    assert!(
        text.contains("early tokens")
            && text.contains("re-attaching to the running turn")
            && text.contains("late tokens"),
        "{text}"
    );
    assert!(!text.contains(&STREAM_DROPPED_NOTICE[1..40]));
    assert_eq!(dones(&events), 1);
    assert_eq!(
        events.last(),
        Some(&ChatEvent::done(Some("early tokens late tokens")))
    );
    assert_eq!(s.count("/attach"), 1);
}

#[tokio::test]
async fn without_a_reattach_path_a_drop_settles_with_notice_and_synthesized_done() {
    let s = Server::start(|_| {
        Reply::Stream(vec![
            line(json!({ "type": "token", "text": "early" })),
            Step::Die,
        ])
    })
    .await;
    let (events, r) = run(&client(&s), "/chat", &CancellationToken::new(), &fast()).await;
    r.expect("ok");
    assert!(texts(&events).contains("connection to the engine dropped mid-turn"));
    assert_eq!(events.last(), Some(&ChatEvent::done(None)));
}

#[tokio::test]
async fn a_clean_stream_is_untouched_and_pings_are_swallowed() {
    let s = Server::start(|_| {
        Reply::Stream(vec![
            line(json!({ "type": "ping" })),
            line(json!({ "type": "token", "text": "all good" })),
            line(json!({ "type": "done" })),
        ])
    })
    .await;
    let (events, _) = run(&client(&s), "/chat", &CancellationToken::new(), &fast()).await;
    assert_eq!(events, vec![tok("all good"), ChatEvent::done(None)]);
}

#[tokio::test]
async fn hanging_initial_headers_attach_once_without_repeating_the_prompt() {
    let s = Server::start(|r| match r.path.as_str() {
        "/chat" => Reply::HangHeaders,
        _ => Reply::Stream(vec![line(
            json!({ "type": "done", "text": "recovered work" }),
        )]),
    })
    .await;
    let stop = CancellationToken::new();
    let (events, _) = run(
        &client(&s),
        "/chat",
        &stop,
        &fast().reattach("/attach", &NO_BODY),
    )
    .await;
    assert_eq!(
        events.last(),
        Some(&ChatEvent::done(Some("recovered work")))
    );
    assert_eq!((s.count("/chat"), s.count("/attach")), (1, 1));
    assert!(!stop.is_cancelled());
}

#[tokio::test]
async fn a_stalled_reader_is_reattached_with_the_latest_turn_body() {
    let s = Server::start(|r| match r.path.as_str() {
        "/api/chat" => Reply::Stream(vec![
            line(json!({ "type": "turn-snapshot", "snapshot": { "turnId": "owned-turn", "sessionId": null, "startedAt": 1, "running": true, "prompt": "hi", "text": "", "pending": [] } })),
            Step::Sleep(30_000),
        ]),
        _ => Reply::Stream(vec![line(json!({ "type": "done", "text": "full answer" }))]),
    })
    .await;
    // Chat uses the default 45 s deadline; drive the same logic through the client with a short one.
    let turn = std::sync::Mutex::new(None::<String>);
    let body = || {
        turn.lock()
            .expect("turn")
            .clone()
            .map_or_else(|| json!({}), |t| json!({ "turnId": t }))
    };
    let mut events = Vec::new();
    client(&s)
        .stream_ndjson(
            "/api/chat",
            &json!({}),
            |e| {
                if let ChatEvent::TurnSnapshot(snap) = &e {
                    *turn.lock().expect("turn") = Some(snap.status.turn_id.clone());
                }
                events.push(e);
            },
            &CancellationToken::new(),
            &fast().reattach("/api/chat/attach", &body),
        )
        .await
        .expect("ok");
    assert_eq!(
        s.bodies("/api/chat/attach"),
        vec![json!({ "turnId": "owned-turn" })]
    );
    assert_eq!(s.count("/api/chat"), 1);
    assert_eq!(events.last(), Some(&ChatEvent::done(Some("full answer"))));
}

#[tokio::test]
async fn pings_keep_a_long_healthy_tool_alive_past_the_idle_deadline() {
    let mut steps = Vec::new();
    // 2.5 s of pings, longer than the deadline.
    for _ in 0..25 {
        steps.push(Step::Sleep(100));
        steps.push(line(json!({ "type": "ping" })));
    }
    steps.push(line(
        json!({ "type": "done", "text": "long work complete" }),
    ));
    let s = Server::start(move |_| Reply::Stream(steps.clone())).await;
    let (events, _) = run(
        &client(&s),
        "/chat",
        &CancellationToken::new(),
        &fast().reattach("/attach", &NO_BODY),
    )
    .await;
    assert_eq!(events, vec![ChatEvent::done(Some("long work complete"))]);
    assert_eq!(s.count("/attach"), 0);
}

#[tokio::test]
async fn malformed_traffic_does_not_postpone_recovery() {
    let s = Server::start(|r| match r.path.as_str() {
        "/chat" => {
            let mut steps = Vec::new();
            // Junk every 100 ms for 10 s against the 2 s deadline: a reader that let junk reset it would not recover in time.
            for _ in 0..100 {
                steps.push(Step::Sleep(100));
                steps.push(Step::Raw("{not json\n[1,2]\n{\"type\":5}\n".to_owned()));
            }
            steps.push(Step::Sleep(30_000));
            Reply::Stream(steps)
        }
        _ => Reply::Stream(vec![line(json!({ "type": "done", "text": "recovered" }))]),
    })
    .await;
    let started = Instant::now();
    let (events, _) = run(
        &client(&s),
        "/chat",
        &CancellationToken::new(),
        &fast().reattach("/attach", &NO_BODY),
    )
    .await;
    assert_eq!(events.last(), Some(&ChatEvent::done(Some("recovered"))));
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn an_ambiguous_initial_network_failure_attaches_instead_of_resending_the_prompt() {
    let s = Server::start(|r| match r.path.as_str() {
        "/chat" => Reply::Close,
        _ => Reply::Stream(vec![line(json!({ "type": "done", "text": "adopted" }))]),
    })
    .await;
    let (events, _) = run(
        &client(&s),
        "/chat",
        &CancellationToken::new(),
        &fast().reattach("/attach", &NO_BODY),
    )
    .await;
    assert_eq!((s.count("/chat"), s.count("/attach")), (1, 1));
    assert_eq!(events.last(), Some(&ChatEvent::done(Some("adopted"))));
}

#[tokio::test]
async fn transient_attach_statuses_retry_only_the_attach_endpoint() {
    let n = std::sync::atomic::AtomicUsize::new(0);
    let s = Server::start(move |r| match r.path.as_str() {
        "/chat" => Reply::Stream(vec![Step::Die]),
        _ => match n.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
            0 => Reply::Json(503, json!({})),
            1 => Reply::Json(408, json!({})),
            2 => Reply::Json(429, json!({})),
            3 => Reply::Json(500, json!({})),
            _ => Reply::Stream(vec![line(json!({ "type": "done", "text": "survived" }))]),
        },
    })
    .await;
    let (events, _) = run(
        &client(&s),
        "/chat",
        &CancellationToken::new(),
        &fast().reattach("/attach", &NO_BODY),
    )
    .await;
    assert_eq!((s.count("/chat"), s.count("/attach")), (1, 5));
    assert_eq!(dones(&events), 1);
    assert_eq!(events.last(), Some(&ChatEvent::done(Some("survived"))));
}

#[tokio::test]
async fn a_final_attach_404_or_403_settles_with_its_own_explanation() {
    for (status, want) in [
        (
            404,
            "[backend is out of date - close the GUI server window and relaunch (launcher \u{2192} G)]",
        ),
        (403, "[backend error 403]"),
    ] {
        let s = Server::start(move |r| match r.path.as_str() {
            "/chat" => Reply::Stream(vec![Step::Die]),
            _ => Reply::Json(status, json!({})),
        })
        .await;
        let (events, _) = run(
            &client(&s),
            "/chat",
            &CancellationToken::new(),
            &fast().reattach("/attach", &NO_BODY),
        )
        .await;
        assert_eq!(s.count("/attach"), 1);
        assert_eq!(dones(&events), 1);
        assert_eq!(events[events.len() - 2], tok(want));
    }
}

#[tokio::test]
async fn repeated_transient_failures_exhaust_a_finite_attach_budget_and_settle() {
    let s = Server::start(|r| match r.path.as_str() {
        "/chat" => Reply::Stream(vec![Step::Die]),
        _ => Reply::Json(503, json!({})),
    })
    .await;
    let opts = fast()
        .reattach_delay(Duration::from_millis(1))
        .reattach("/attach", &NO_BODY);
    let (events, _) = run(&client(&s), "/chat", &CancellationToken::new(), &opts).await;
    assert_eq!(s.count("/chat"), 1);
    assert_eq!(s.count("/attach"), 60);
    assert_eq!(events[events.len() - 2], tok(STREAM_DROPPED_NOTICE));
    assert_eq!(dones(&events), 1);
}

#[tokio::test]
async fn stop_interrupts_retry_backoff_without_attaching_or_emitting_done() {
    let s = Server::start(|_| Reply::Stream(vec![Step::Die])).await;
    let stop = CancellationToken::new();
    let later = stop.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(150)).await;
        later.cancel();
    });
    let started = Instant::now();
    let opts = fast()
        .reattach_delay(Duration::from_secs(30))
        .reattach("/attach", &NO_BODY);
    let (events, r) = run(&client(&s), "/chat", &stop, &opts).await;
    r.expect("ok");
    // Far below the 30 s back-off; a loaded runner can take seconds to get there.
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(s.count("/attach"), 0);
    assert_eq!(dones(&events), 0);
}

#[tokio::test]
async fn stop_interrupts_a_pending_read_and_suppresses_recovery() {
    let s = Server::start(|_| {
        Reply::Stream(vec![
            line(json!({ "type": "token", "text": "reading" })),
            Step::Sleep(30_000),
        ])
    })
    .await;
    let stop = CancellationToken::new();
    let mut events = Vec::new();
    // Stopped by the first event, so the read after it is the pending one.
    let _ = client(&s)
        .stream_ndjson(
            "/chat",
            &json!({ "text": "hi" }),
            |e| {
                events.push(e);
                stop.cancel();
            },
            &stop,
            &StreamOptions::new().reattach("/attach", &NO_BODY),
        )
        .await;
    assert_eq!(events, vec![tok("reading")]);
    assert_eq!(s.count("/attach"), 0);
}

#[tokio::test]
async fn no_reattach_callers_have_no_idle_deadline_and_keep_an_unterminated_final_line() {
    let s = Server::start(|_| {
        Reply::Stream(vec![
            line(json!({ "type": "token", "text": "waiting" })),
            // Silent for longer than the connection timeout below.
            Step::Sleep(1_500),
            Step::Raw(r#"{"type":"done","text":"late final"}"#.to_owned()),
        ])
    })
    .await;
    let (events, _) = run(
        &client(&s),
        "/chat",
        &CancellationToken::new(),
        // Time enough for a loaded runner to connect and answer with its headers.
        &StreamOptions::new().connection_timeout(Duration::from_secs(1)),
    )
    .await;
    assert_eq!(
        events,
        vec![tok("waiting"), ChatEvent::done(Some("late final"))]
    );
}

#[tokio::test]
async fn a_clean_tail_close_is_normal_without_notices_or_synthetic_done() {
    let s = Server::start(|_| {
        Reply::Stream(vec![line(
            json!({ "type": "token", "text": "lane released" }),
        )])
    })
    .await;
    let (events, _) = run(
        &client(&s),
        "/watch",
        &CancellationToken::new(),
        &fast().tail(),
    )
    .await;
    assert_eq!(events, vec![tok("lane released")]);
    assert_eq!(s.count("/watch"), 1);
}

#[tokio::test]
async fn the_done_behind_an_error_is_read_and_nothing_else() {
    let error = json!({ "type": "error", "message": "notes.pdf could not be read." });
    let refused = ChatEvent::Error("notes.pdf could not be read.".to_owned());
    let done = || line(json!({ "type": "done" }));
    let open = Step::Sleep(30_000);
    let both = vec![refused.clone(), ChatEvent::done(None)];
    let alone = vec![refused];
    for (what, after, tail, want) in [
        ("done", vec![done()], false, &both),
        (
            "ping, done, open socket",
            vec![line(json!({ "type": "ping" })), done(), open.clone()],
            false,
            &both,
        ),
        ("closed", vec![], false, &alone),
        ("open socket", vec![open], false, &alone),
        (
            "another event",
            vec![line(json!({ "type": "token", "text": "late" })), done()],
            false,
            &alone,
        ),
        ("a followed agent", vec![done()], true, &alone),
    ] {
        let steps: Vec<Step> = std::iter::once(line(error.clone())).chain(after).collect();
        let s = Server::start(move |_| Reply::Stream(steps.clone())).await;
        let opts = if tail {
            fast().tail()
        } else {
            fast().reattach("/attach", &NO_BODY)
        };
        let (events, r) = run(&client(&s), "/chat", &CancellationToken::new(), &opts).await;
        assert!(r.is_ok(), "{what}: {r:?}");
        assert_eq!(&events, want, "{what}");
        assert_eq!(s.count("/attach"), 0, "{what}");
    }
}

#[tokio::test]
async fn an_already_stopped_caller_never_posts() {
    let s = Server::start(|_| Reply::Stream(vec![])).await;
    let stop = CancellationToken::new();
    stop.cancel();
    let (events, r) = run(&client(&s), "/chat", &stop, &fast()).await;
    r.expect("ok");
    assert_eq!(events, Vec::new());
    assert_eq!(s.paths(), Vec::<String>::new());
}

#[tokio::test]
async fn recovery_events_fail_with_an_error_and_no_synthetic_done() {
    let s = Server::start(|r| match r.path.as_str() {
        "/chat" => Reply::Stream(vec![Step::Die]),
        _ => Reply::Json(404, json!({})),
    })
    .await;
    let (events, r) = run(
        &client(&s),
        "/chat",
        &CancellationToken::new(),
        &fast().reattach("/attach", &NO_BODY).recovery_events(),
    )
    .await;
    assert!(matches!(r, Err(ApiError::Stream(_))), "{r:?}");
    let states: Vec<ConnectionState> = events
        .iter()
        .filter_map(|e| {
            if let ChatEvent::Connection { state, .. } = e {
                Some(*state)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        states,
        vec![ConnectionState::Reconnecting, ConnectionState::Failed]
    );
    assert_eq!(dones(&events), 0);
    assert_eq!(texts(&events), "");
}

#[tokio::test]
async fn chat_sends_a_request_id_attaches_by_it_and_cancels_the_adopted_turn() {
    let s = Server::start(|r| match r.path.as_str() {
        "/api/chat" => Reply::Stream(vec![line(json!({ "type": "token", "text": "a" })), Step::Die]),
        "/api/chat/attach" => Reply::Stream(vec![
            line(json!({ "type": "turn-snapshot", "snapshot": { "turnId": "T9", "sessionId": "s", "startedAt": 1, "running": true, "prompt": "hi", "text": "a", "pending": [] } })),
            line(json!({ "type": "permission", "id": "p", "tool": "bash", "detail": "ls", "options": [{ "optionId": "allow", "name": "Allow" }], "future": 1 })),
            line(json!({ "type": "done", "text": "ab" })),
        ]),
        _ => Reply::Json(200, json!({ "ok": true, "data": { "cancelled": true } })),
    })
    .await;
    let chat = Chat::new(client(&s));
    let mut events = Vec::new();
    chat.send_prompt(&SendPrompt::new("hi"), |e| events.push(e))
        .await
        .expect("turn");
    let sent = &s.bodies("/api/chat")[0];
    let rid = sent["requestId"].as_str().expect("request id");
    assert_eq!(rid.len(), 36);
    assert_eq!(
        s.bodies("/api/chat/attach"),
        vec![json!({ "requestId": rid })]
    );
    assert!(matches!(
        &events[1],
        ChatEvent::Connection {
            state: ConnectionState::Reconnecting,
            ..
        }
    ));
    assert!(matches!(&events[3], ChatEvent::Permission(p) if p.options[0].option_id == "allow"));
    assert_eq!(events.last(), Some(&ChatEvent::done(Some("ab"))));
    // As in bridge.ts, the identity outlives the reader: Stop names the adopted turn, never "whatever runs".
    assert_eq!(
        chat.cancel().await.expect("cancel").map(|c| c.cancelled),
        Some(true)
    );
    assert_eq!(s.bodies("/api/chat/cancel")[0], json!({ "turnId": "T9" }));
    chat.attach(None, |_| {}).await.expect("attach");
    assert_eq!(s.bodies("/api/chat/attach")[1], json!({ "requestId": rid }));
    assert!(matches!(
        Chat::new(client(&s)).attach(None, |_| {}).await,
        Err(ApiError::NoTurnIdentity)
    ));
}

/// The guard against sending an unknown value must not refuse a user who types its escaped form.
#[tokio::test]
async fn a_prompt_may_contain_the_text_of_the_unknown_marker() {
    let s = Server::start(|_| Reply::Stream(vec![line(json!({ "type": "done" }))])).await;
    let text = r"why is it \u0000unknown here?";
    Chat::new(client(&s))
        .send_prompt(&SendPrompt::new(text), |_| {})
        .await
        .expect("sent");
    assert_eq!(s.bodies("/api/chat")[0]["text"], text);
}

#[tokio::test]
async fn unknown_events_pass_through_with_their_json() {
    let s = Server::start(|_| {
        Reply::Stream(vec![
            line(json!({ "type": "brand-new", "x": 1 })),
            line(json!({ "type": "token" })),
            line(json!({ "type": "done" })),
        ])
    })
    .await;
    let (events, _) = run(&client(&s), "/chat", &CancellationToken::new(), &fast()).await;
    assert_eq!(
        events[0],
        ChatEvent::Other(json!({ "type": "brand-new", "x": 1 }))
    );
    assert_eq!(events[1], ChatEvent::Other(json!({ "type": "token" })));
}
