// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! How the agent reads, drives and looks at the preview panel, which only the window can: a tool's request is held
//! until the window takes it, does it in the sandboxed frame and posts what came of it (`/api/preview/inspect`,
//! `/act`, `/inspect/next`, `/inspect/result`), and the window keeps its newest picture here for
//! `preview_screenshot` (`/api/preview/shot-cache`, `/shot`). `preview/open` stays with the TypeScript engine: it
//! speaks into the chat. The document of the frame (`preview/serve`) is the group `preview-files`.
//!
//! The glow of the panel belongs to the chat, so the TypeScript engine is told which tool looks.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use hyper::header::HeaderMap;
use lucid_attach::preview_inspect_relay::{InspectCommand, InspectRelay, QueuedInspect};
use serde_json::{Map, Value, json};

use crate::agent_sender::Senders;
use crate::local::{self, Asked, Local, Outcome};
use crate::log::log;

/// How long a tool waits for the window.
pub const HOLD: Duration = Duration::from_secs(8);
/// The largest body of a tool's request: these are all in the query.
const TOOL_BODY_MAX: u64 = 64 * 1024;

/// The group `preview-relay`.
#[derive(Debug)]
pub struct PreviewRelay {
    relay: Mutex<InspectRelay<Option<Value>>>,
    shot: Mutex<Option<String>>,
    senders: Senders,
    hold: Duration,
}

fn done(data: Value) -> Outcome {
    let answer = [
        ("ok".to_owned(), Value::Bool(true)),
        ("data".to_owned(), data),
    ];
    Outcome::json(&Value::Object(answer.into_iter().collect()))
}

fn locked<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A queued command as the window reads it: a field not named is not there.
fn as_sent(queued: QueuedInspect) -> Value {
    let QueuedInspect { id, command } = queued;
    let fields = [
        ("selector", command.selector),
        ("what", command.what),
        ("action", command.action),
        ("value", command.value),
    ];
    let command: Map<String, Value> = fields
        .into_iter()
        .filter_map(|(name, value)| Some((name.to_owned(), Value::String(value?))))
        .collect();
    json!({ "id": id, "command": command })
}

impl PreviewRelay {
    /// Nothing queued and no picture. `hold` is [`HOLD`] outside tests.
    #[must_use]
    pub fn new(senders: Senders, hold: Duration) -> Self {
        Self {
            relay: Mutex::new(InspectRelay::new()),
            shot: Mutex::default(),
            senders,
            hold,
        }
    }

    fn note(&self, kind: &str) {
        let said = json!({ "op": "activity", "kind": kind });
        if let Err(why) = self.senders.tell(&said) {
            log(format_args!("the preview panel does not glow: {why}"));
        }
    }

    /// Queues `command` and waits for what the window says of it; after the wait, `silent`.
    fn held(&self, command: &InspectCommand, silent: &str) -> Outcome {
        let (id, answer) = locked(&self.relay).enqueue(command);
        let result = answer.recv_timeout(self.hold).ok().or_else(|| {
            // Answers are sent under the lock: after this none is still on its way.
            locked(&self.relay).abandon(&id, Some(json!({ "error": silent })));
            answer.try_recv().ok()
        });
        let mut data = Map::new();
        // What the window posted without a result stays without one.
        if let Some(Some(result)) = result {
            data.insert("result".to_owned(), result);
        }
        done(Value::Object(data))
    }
}

impl Local for PreviewRelay {
    fn group(&self) -> &'static str {
        "preview-relay"
    }

    fn takes(&self, asked: &Asked<'_>) -> bool {
        matches!(
            asked.path,
            "/api/preview/inspect"
                | "/api/preview/act"
                | "/api/preview/inspect/next"
                | "/api/preview/shot"
        ) || (asked.method == "POST"
            && matches!(
                asked.path,
                "/api/preview/inspect/result" | "/api/preview/shot-cache"
            ))
    }

    fn agent_route(&self, asked: &Asked<'_>) -> bool {
        matches!(
            asked.path,
            "/api/preview/inspect" | "/api/preview/act" | "/api/preview/shot"
        )
    }

    fn body_max(&self, asked: &Asked<'_>) -> Option<(u64, Outcome)> {
        self.agent_route(asked).then(|| {
            (
                TOOL_BODY_MAX,
                Outcome::error(hyper::StatusCode::PAYLOAD_TOO_LARGE, "too long"),
            )
        })
    }

    fn answer_agent(&self, asked: &Asked<'_>, sent: &HeaderMap, body: &[u8]) -> Outcome {
        self.senders
            .admit(asked, sent, body, || self.answer(asked, body))
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        match asked.path {
            "/api/preview/inspect" => {
                self.note("inspect");
                let command = InspectCommand {
                    selector: asked.param("selector"),
                    what: asked.param("what"),
                    ..InspectCommand::default()
                };
                self.held(
                    &command,
                    "no preview is open (or it didn't respond). Open a preview first, then inspect it",
                )
            }
            "/api/preview/act" => {
                self.note("act");
                let command = InspectCommand {
                    action: asked.param("action"),
                    selector: asked.param("selector"),
                    value: asked.param("value"),
                    ..InspectCommand::default()
                };
                self.held(
                    &command,
                    "no preview is open (or it didn't respond). Open a preview first, then act on it",
                )
            }
            "/api/preview/inspect/next" => done(
                locked(&self.relay)
                    .next()
                    .map_or_else(|| json!({ "none": true }), as_sent),
            ),
            "/api/preview/inspect/result" => match local::body_json(body) {
                Ok(mut body) => {
                    let result = body.get_mut("result").map(Value::take);
                    let resolved = body["id"]
                        .as_str()
                        .is_some_and(|id| locked(&self.relay).resolve(id, result));
                    done(json!({ "resolved": resolved }))
                }
                Err(failed) => failed,
            },
            "/api/preview/shot-cache" => {
                // A body that is no JSON keeps the picture there was.
                let sent = local::body_json(body).ok();
                let png = sent
                    .as_ref()
                    .and_then(|body| body["png"].as_str())
                    .filter(|png| png.starts_with("data:image/"));
                let mut shot = locked(&self.shot);
                if let Some(png) = png {
                    *shot = Some(png.to_owned());
                }
                done(json!({ "cached": shot.is_some() }))
            }
            "/api/preview/shot" => {
                self.note("screenshot");
                done(json!({ "png": *locked(&self.shot) }))
            }
            _ => Outcome::error(hyper::StatusCode::NOT_FOUND, "not found"),
        }
    }
}
