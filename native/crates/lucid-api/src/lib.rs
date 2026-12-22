// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-api`: the typed client of the engine HTTP API: request and response types, NDJSON streams, token handling.
//!
//! Replaces `desktop/renderer/bridge.ts` (ADR-R001). [`Client`] is the transport (token header, loopback Host and
//! Origin, JSON envelope); [`Client::stream_ndjson`] is the turn-stream reader with mid-turn re-attach ported from
//! `desktop/renderer/ndjson_stream.ts`; [`Chat`] holds the one-turn-at-a-time chat state of `bridge.ts`.
//! `PORTING.md` maps every `bridge.ts` export to its Rust counterpart.

// Route families of `bridge.ts`, one module each (PORTING.md). Their items are reached as `lucid_api::<family>::<Item>`.
pub mod agents;
pub mod app;
pub mod creator;
pub mod fleet;
pub mod knowledge;
pub mod personal;
pub mod providers;
pub mod remote;
pub mod security;
pub mod sessions;
pub mod skills;
pub mod voice;
pub mod workspace;

mod chat;
mod client;
mod error;
mod event;
mod health;
mod json;
mod ndjson;

/// The lenient reader for an engine reply an area parses itself.
pub use json::from_slice as from_json_slice;
mod settings;
pub mod stream_end;

pub use chat::{
    CancelReply, Chat, ChatStop, ChatTurn, ImageInput, PermissionReply, SendPrompt, ShareCounts,
    TurnSnapshot, TurnStatus,
};
pub use client::{Client, TOKEN_HEADER};
pub use error::ApiError;
pub use event::{
    ChatEvent, ConnectionState, PendingCall, PermissionOption, PermissionRequest, ToolEvent,
};
pub use health::{
    EngineHealth, HealthLast, HealthTick, LaneHealth, LaneTick, MasterHealth, MasterTick,
    SessionHealth,
};
pub use json::parse_json;
pub use ndjson::{Reattach, StreamOptions};
pub use settings::{Attribution, AttributionSource, ProfileSettings, SettingsUpdate, UserRole};

/// Re-exported so callers can stop a stream without naming `tokio-util` themselves.
pub use tokio_util::sync::CancellationToken;
