// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The chat event union (`desktop/renderer/chat_events.ts`), as the turn streams deliver it.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::TurnSnapshot;

/// One event of a turn stream (`/api/chat`, `/api/chat/attach`, `/api/goal`, fleet lanes).
///
/// The events the chat path acts on are typed. Every other event, and a known type whose fields do not match,
/// arrives as [`ChatEvent::Other`] with its JSON intact: the engine owns the payload, and `ndjson_stream.ts` passes
/// any object with a string `type` through. Unknown fields of a typed event are ignored.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ChatEvent {
    /// The running turn's identity and what it has said so far (sent first on attach).
    TurnSnapshot(TurnSnapshot),
    /// The client's own connection notice while re-attaching (never on the wire).
    Connection {
        /// Re-attaching, or recovery gave up.
        state: ConnectionState,
        /// The user-facing line.
        message: String,
    },
    /// Assistant text.
    Token(String),
    /// Model reasoning text.
    Thinking(String),
    /// A tool call started.
    Tool(ToolEvent),
    /// The agent asks to run a tool (Ask mode); answer with [`crate::Chat::respond_permission`].
    Permission(PermissionRequest),
    /// The turn ended. `text` is the authoritative full reply.
    Done {
        /// The full assistant reply, which reconciles lossy streaming.
        text: Option<String>,
        /// The model the turn ran on.
        model: Option<String>,
        /// The turn died of a provider usage limit after output.
        usage_limit: Option<bool>,
        /// The provider refused the request with this HTTP status; the reply is its error.
        provider_status: Option<u16>,
    },
    /// A turn failed before or while running (terminal).
    Error(String),
    /// A fleet lane's turn failed (terminal).
    LaneError(String),
    /// Any other event, as sent.
    Other(Value),
}

/// The state carried by [`ChatEvent::Connection`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ConnectionState {
    /// The stream dropped and the client is re-attaching.
    Reconnecting,
    /// Recovery is impossible; the turn may still run on the engine.
    Failed,
}

/// The fields of a `tool` event the client reads. The inline code preview stays in [`ToolEvent::code`] as JSON.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct ToolEvent {
    /// omp's tool call id.
    pub id: Option<String>,
    /// omp's coarse ACP kind (`other` for custom and MCP tools).
    pub name: String,
    /// What the call does, in words.
    pub detail: String,
    /// The inline code or diff preview.
    pub code: Option<Value>,
    /// The bounded, code-stripped arguments.
    pub input: Option<String>,
    /// The agent's own intent phrase.
    pub intent: Option<String>,
    /// `open`, `done` or `failed` (fleet lanes).
    pub status: Option<String>,
    /// How long the call took.
    #[serde(rename = "elapsedMs")]
    pub elapsed_ms: Option<f64>,
}

/// One way to answer a [`PermissionRequest`].
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PermissionOption {
    /// The id to send back.
    pub option_id: String,
    /// The label.
    pub name: String,
    /// ACP's option kind (`allow_once`, `reject_once`, ...).
    pub kind: Option<String>,
}

/// A forwarded tool-permission request.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PermissionRequest {
    /// The request id to answer.
    pub id: String,
    /// The tool.
    pub tool: String,
    /// What it wants to do.
    pub detail: String,
    /// The answers on offer.
    pub options: Vec<PermissionOption>,
    /// The URL a network call targets.
    pub url: Option<String>,
    /// The call leaves the machine.
    pub egress: Option<bool>,
    /// The call reads or writes a local file.
    pub local_file: Option<bool>,
    /// The call runs a program.
    pub exec: Option<bool>,
    /// The program it runs.
    pub program: Option<String>,
    /// Why the engine asks.
    pub reason: Option<String>,
    /// The engine marks the call dangerous.
    pub danger: Option<bool>,
    /// A line more about why it asks: whose rule would have let the call through.
    pub note: Option<String>,
}

/// An open call the engine is waiting on (`pending` lists in snapshots and health).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PendingCall {
    /// What the call is.
    pub label: String,
    /// How long it has been open.
    pub elapsed_ms: f64,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum Known {
    TurnSnapshot {
        snapshot: TurnSnapshot,
    },
    Connection {
        state: ConnectionState,
        message: String,
    },
    Token {
        text: String,
    },
    Thinking {
        text: String,
    },
    Tool(ToolEvent),
    Permission(PermissionRequest),
    #[serde(rename_all = "camelCase")]
    Done {
        text: Option<String>,
        model: Option<String>,
        usage_limit: Option<bool>,
        provider_status: Option<u16>,
    },
    Error {
        message: String,
    },
    LaneError {
        message: String,
    },
}

impl ChatEvent {
    /// Classify one decoded NDJSON object. Never fails: anything not typed here is [`ChatEvent::Other`].
    pub fn from_value(value: Value) -> Self {
        match Known::deserialize(&value) {
            Ok(Known::TurnSnapshot { snapshot }) => Self::TurnSnapshot(snapshot),
            Ok(Known::Connection { state, message }) => Self::Connection { state, message },
            Ok(Known::Token { text }) => Self::Token(text),
            Ok(Known::Thinking { text }) => Self::Thinking(text),
            Ok(Known::Tool(t)) => Self::Tool(t),
            Ok(Known::Permission(p)) => Self::Permission(p),
            Ok(Known::Done {
                text,
                model,
                usage_limit,
                provider_status,
            }) => Self::Done {
                text,
                model,
                usage_limit,
                provider_status,
            },
            Ok(Known::Error { message }) => Self::Error(message),
            Ok(Known::LaneError { message }) => Self::LaneError(message),
            Err(_) => Self::Other(value),
        }
    }

    /// A `done` with only the reconciling text, as tests and synthesized ends build it.
    pub fn done(text: Option<&str>) -> Self {
        Self::Done {
            text: text.map(str::to_owned),
            model: None,
            usage_limit: None,
            provider_status: None,
        }
    }
}
