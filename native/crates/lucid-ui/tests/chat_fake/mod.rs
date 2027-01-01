// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! [`stream_over`]: a turn stream for the fake engines of the chat tests, fed by their `call`.

use lucid_api::{ChatEvent, ConnectionState, stream_end};
use lucid_ui::areas::{Engine, EngineCall, EngineError, EngineStream, StreamCall, StreamSink};
use serde_json::{Value, json};

/// Streams `call` over `engine.call`: the reply to `/api/chat` or `/api/chat/attach` is the turn's
/// NDJSON. As with `ApiEngine`, a reply with no terminal event leaves the turn running, a failure
/// comes as a `connection` event and then the end, and Stop ends the read before it asks
/// `/api/chat/cancel`. A reply scripts a drop with its own `connection` line.
pub(crate) fn stream_over<E: Engine + Clone + Send + Sync + 'static>(
    engine: &E,
    call: StreamCall,
) -> EngineStream {
    let (stream, sink) = EngineStream::new();
    let call = match call {
        StreamCall::Send(p) => {
            let mut body = json!({ "text": p.text });
            if !p.images.is_empty() {
                body["images"] = json!(p.images);
            }
            if !p.attachments.is_empty() {
                body["attachments"] = json!(p.attachments);
            }
            EngineCall::post("/api/chat", body.to_string())
        }
        StreamCall::Attach { turn_id } => {
            EngineCall::post("/api/chat/attach", json!({ "turnId": turn_id }).to_string())
        }
        other => panic!("not scripted: {other:?}"),
    };
    let canceller = engine.clone();
    sink.on_cancel(move |sink| {
        sink.finish(Ok(()));
        canceller.call(
            EngineCall::post("/api/chat/cancel", "{}"),
            Box::new(move |r| sink.stopped(r.map(drop))),
        );
    });
    engine.call(
        call,
        Box::new(move |r| match r {
            Ok(body) => feed(&sink, &body),
            Err(e) => {
                let why = match e {
                    EngineError::Failed(why) => why,
                    e => e.to_string(),
                };
                fail(&sink, why);
            }
        }),
    );
    stream
}

fn fail(sink: &StreamSink, message: String) {
    sink.push(ChatEvent::Connection {
        state: ConnectionState::Failed,
        message: message.clone(),
    });
    sink.finish(Err(EngineError::Failed(message)));
}

fn feed(sink: &StreamSink, body: &str) {
    for line in body.lines().filter(|l| !l.trim().is_empty()) {
        let v: Value = serde_json::from_str(line).expect("a JSON event");
        let terminal = v["type"].as_str().is_some_and(stream_end::is_terminal);
        match ChatEvent::from_value(v) {
            ChatEvent::Connection {
                state: ConnectionState::Failed,
                message,
            } => return fail(sink, message),
            e => sink.push(e),
        }
        if terminal {
            return sink.finish(Ok(()));
        }
    }
}
