// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The chat routes: send, attach, detach, cancel, status, permission (the chat half of `bridge.ts`).

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::{ApiError, ChatEvent, Client, PendingCall, StreamOptions};

const ATTACH: &str = "/api/chat/attach";
const BOUNDED: Duration = Duration::from_secs(10);

/// The running turn as `GET /api/chat/status` reports it (`desktop/turn_recovery.ts`).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TurnStatus {
    /// The turn's stable id.
    pub turn_id: String,
    /// The omp session it runs in, when one exists yet.
    pub session_id: Option<String>,
    /// Start time, epoch milliseconds.
    pub started_at: f64,
    /// Still running.
    pub running: bool,
}

/// A [`TurnStatus`] plus what the turn has said so far, sent first on attach.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[non_exhaustive]
pub struct TurnSnapshot {
    /// The turn's identity and state.
    #[serde(flatten)]
    pub status: TurnStatus,
    /// The prompt that started it.
    pub prompt: String,
    /// The assistant text so far.
    pub text: String,
    /// Open calls the turn waits on.
    pub pending: Vec<PendingCall>,
}

/// A pasted image sent with a prompt.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ImageInput {
    /// Base64 bytes.
    pub data: String,
    /// The MIME type.
    pub mime_type: String,
}

impl ImageInput {
    /// An image from base64 `data` of `mime_type`.
    pub fn new(data: impl Into<String>, mime_type: impl Into<String>) -> Self {
        Self {
            data: data.into(),
            mime_type: mime_type.into(),
        }
    }
}

/// How many guests watch and edit a live share (P-PREVIEW-PWA.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ShareCounts {
    /// View-only guests.
    pub view: u32,
    /// Editing guests.
    pub edit: u32,
}

impl ShareCounts {
    /// Counts of `view` and `edit` guests.
    pub fn new(view: u32, edit: u32) -> Self {
        Self { view, edit }
    }
}

/// One prompt for `POST /api/chat`. Build with [`SendPrompt::new`] and the `with_*` methods.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct SendPrompt {
    /// What the user typed.
    pub text: String,
    /// Pasted images.
    pub images: Vec<ImageInput>,
    /// The guest who drove this turn, for collab attribution.
    pub from: Option<String>,
    /// Live share counts.
    pub share: Option<ShareCounts>,
    /// Staged attachment ids (`/api/attachments`).
    pub attachments: Vec<String>,
}

impl SendPrompt {
    /// A prompt of `text` alone.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    /// Adds pasted images.
    #[must_use]
    pub fn with_images(mut self, images: Vec<ImageInput>) -> Self {
        self.images = images;
        self
    }

    /// Attributes the turn to a guest.
    #[must_use]
    pub fn with_from(mut self, from: impl Into<String>) -> Self {
        self.from = Some(from.into());
        self
    }

    /// Adds live share counts.
    #[must_use]
    pub fn with_share(mut self, share: ShareCounts) -> Self {
        self.share = Some(share);
        self
    }

    /// Adds staged attachment ids.
    #[must_use]
    pub fn with_attachments(mut self, ids: Vec<String>) -> Self {
        self.attachments = ids;
        self
    }

    /// The wire body, as `streamChat` builds it: empty lists and absent fields are left out.
    fn body(&self, request_id: &str) -> Value {
        let mut b = Map::new();
        b.insert("text".into(), json!(self.text));
        b.insert("requestId".into(), json!(request_id));
        if !self.images.is_empty() {
            b.insert("images".into(), json!(self.images));
        }
        if let Some(from) = self.from.as_deref().filter(|f| !f.is_empty()) {
            b.insert("from".into(), json!(from));
        }
        if let Some(share) = self.share {
            b.insert("share".into(), json!(share));
        }
        if !self.attachments.is_empty() {
            b.insert("attachments".into(), json!(self.attachments));
        }
        Value::Object(b)
    }
}

/// `POST /api/chat/cancel`'s `data`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct CancelReply {
    /// The engine cancelled the turn.
    pub cancelled: bool,
}

/// `POST /api/chat/permission`'s `data`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct PermissionReply {
    /// The request was still open and is now answered.
    pub resolved: bool,
}

/// Which turn a cancel or re-attach names.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Identity {
    TurnId(String),
    RequestId(String),
}

impl Identity {
    fn body(&self) -> Value {
        match self {
            Self::TurnId(t) => json!({ "turnId": t }),
            Self::RequestId(r) => json!({ "requestId": r }),
        }
    }
}

#[derive(Debug, Default)]
struct State {
    /// The current turn. It stays after its reader ends, so Stop still names it.
    turn: Option<ChatStop>,
    request_id: Option<String>,
}

/// Stop for one turn. It keeps naming that turn after a later one started, so it never cancels another.
#[derive(Debug, Clone)]
pub struct ChatStop {
    client: Client,
    reader: CancellationToken,
    identity: Arc<Mutex<Identity>>,
}

impl ChatStop {
    fn body(&self) -> Value {
        self.identity
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .body()
    }

    /// Ends the client read of this turn, re-attaching included, and sends nothing.
    pub fn end_read(&self) {
        self.reader.cancel();
    }

    /// Ends the client read of this turn, then asks the engine to cancel it.
    ///
    /// # Errors
    ///
    /// As [`Chat::cancel`].
    pub async fn cancel(&self) -> Result<Option<CancelReply>, ApiError> {
        self.end_read();
        cancel_turn(&self.client, &self.body()).await
    }
}

async fn cancel_turn(client: &Client, body: &Value) -> Result<Option<CancelReply>, ApiError> {
    client.post_checked("/api/chat/cancel", body, BOUNDED).await
}

/// A turn that is registered but not read yet: [`ChatTurn::read`] sends the request.
#[derive(Debug)]
pub struct ChatTurn {
    path: &'static str,
    body: Value,
    stop: ChatStop,
    up: Option<watch::Receiver<bool>>,
}

impl ChatTurn {
    /// Holds re-attaching while `up` is false, as [`StreamOptions::while_up`].
    #[must_use]
    pub fn while_up(mut self, up: watch::Receiver<bool>) -> Self {
        self.up = Some(up);
        self
    }

    /// Stop for this turn. It works before, during and after [`ChatTurn::read`].
    pub fn stop(&self) -> ChatStop {
        self.stop.clone()
    }

    /// Streams the turn to `on_event`. A drop re-attaches to the same turn. A turn that was stopped before this is
    /// never sent.
    ///
    /// # Errors
    ///
    /// As [`Chat::send_prompt`].
    pub async fn read(self, mut on_event: impl FnMut(ChatEvent) + Send) -> Result<(), ApiError> {
        let Self {
            path,
            body,
            stop,
            up,
        } = self;
        let reattach_body = || stop.body();
        let mut opts = StreamOptions::new()
            .reattach(ATTACH, &reattach_body)
            .recovery_events();
        if let Some(up) = up {
            opts = opts.while_up(up);
        }
        stop.client
            .stream_ndjson(
                path,
                &body,
                |event| {
                    if let ChatEvent::TurnSnapshot(snap) = &event {
                        *stop.identity.lock().unwrap_or_else(PoisonError::into_inner) =
                            Identity::TurnId(snap.status.turn_id.clone());
                    }
                    on_event(event);
                },
                &stop.reader,
                &opts,
            )
            .await
    }
}

/// The main chat: one turn at a time, as the composer drives it (`streamChat`, `readChat`, `cancelChat`).
///
/// Sending or attaching stops the previous reader (not the engine's turn). Stop is [`Chat::cancel`]: it ends the
/// client read at once, so the UI settles even when omp is wedged, and asks the engine to cancel the same turn.
#[derive(Debug, Clone)]
pub struct Chat {
    client: Client,
    state: Arc<Mutex<State>>,
}

impl Chat {
    /// The chat of `client`'s engine.
    pub fn new(client: Client) -> Self {
        Self {
            client,
            state: Arc::default(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        // The state is plain data; a panic elsewhere leaves it consistent.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Send a prompt and stream the turn to `on_event` (`sendPrompt`). A drop re-attaches to the same turn.
    ///
    /// # Errors
    ///
    /// [`ApiError::Stream`] when the turn could not be read or recovered; the engine may still be running it, so
    /// the caller keeps the turn recoverable ([`Chat::attach`]).
    pub async fn send_prompt(
        &self,
        prompt: &SendPrompt,
        on_event: impl FnMut(ChatEvent) + Send,
    ) -> Result<(), ApiError> {
        self.begin_prompt(prompt).read(on_event).await
    }

    /// Registers `prompt` as the current turn and stops the previous reader. Nothing is sent until
    /// [`ChatTurn::read`].
    pub fn begin_prompt(&self, prompt: &SendPrompt) -> ChatTurn {
        let request_id = uuid::Uuid::new_v4().to_string();
        let body = prompt.body(&request_id);
        self.lock().request_id = Some(request_id.clone());
        self.begin("/api/chat", body, Identity::RequestId(request_id))
    }

    /// Adopt a running turn (`attachChat`): by `turn_id`, else by the request id of the last prompt sent.
    ///
    /// # Errors
    ///
    /// [`ApiError::NoTurnIdentity`] when there is neither; otherwise as [`Chat::send_prompt`].
    pub async fn attach(
        &self,
        turn_id: Option<&str>,
        on_event: impl FnMut(ChatEvent) + Send,
    ) -> Result<(), ApiError> {
        self.begin_attach(turn_id)?.read(on_event).await
    }

    /// Registers a running turn as the current one, as [`Chat::attach`] names it, and stops the previous reader.
    ///
    /// # Errors
    ///
    /// [`ApiError::NoTurnIdentity`] when there is neither a turn id nor a sent prompt.
    pub fn begin_attach(&self, turn_id: Option<&str>) -> Result<ChatTurn, ApiError> {
        // An empty id is no id, as in `attachChat`.
        let identity = match turn_id.filter(|t| !t.is_empty()) {
            Some(t) => Identity::TurnId(t.to_owned()),
            None => Identity::RequestId(
                self.lock()
                    .request_id
                    .clone()
                    .ok_or(ApiError::NoTurnIdentity)?,
            ),
        };
        Ok(self.begin(ATTACH, identity.body(), identity))
    }

    /// Stop reading the current turn without cancelling it on the engine (`detachChat`).
    pub fn detach(&self) {
        if let Some(turn) = self.lock().turn.take() {
            turn.reader.cancel();
        }
    }

    /// Stop the current turn (`cancelChat`): ends the client read, then asks the engine to cancel that same turn.
    ///
    /// # Errors
    ///
    /// [`ApiError::Status`] when the engine did not confirm (409: the named turn is gone, and no other turn is
    /// cancelled); [`ApiError::Timeout`] after 10 s.
    pub async fn cancel(&self) -> Result<Option<CancelReply>, ApiError> {
        let turn = self.lock().turn.clone();
        match turn {
            Some(turn) => turn.cancel().await,
            None => cancel_turn(&self.client, &json!({})).await,
        }
    }

    /// The running turn, or `None` when there is none (`chatStatus`).
    ///
    /// # Errors
    ///
    /// [`ApiError::Status`] on a non-2xx answer, [`ApiError::Decode`] on a malformed status,
    /// [`ApiError::Timeout`] after 10 s.
    pub async fn status(&self) -> Result<Option<TurnStatus>, ApiError> {
        self.client.get_checked("/api/chat/status", BOUNDED).await
    }

    /// Answer a forwarded permission request (`respondPermission`). `None` denies (the engine fails closed).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn respond_permission(
        &self,
        id: &str,
        option_id: Option<&str>,
    ) -> Result<Option<PermissionReply>, ApiError> {
        self.client
            .post_data(
                "/api/chat/permission",
                &json!({ "id": id, "optionId": option_id }),
            )
            .await
    }

    fn begin(&self, path: &'static str, body: Value, identity: Identity) -> ChatTurn {
        let stop = ChatStop {
            client: self.client.clone(),
            reader: CancellationToken::new(),
            identity: Arc::new(Mutex::new(identity)),
        };
        if let Some(previous) = self.lock().turn.replace(stop.clone()) {
            previous.reader.cancel();
        }
        ChatTurn {
            path,
            body,
            stop,
            up: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_body_leaves_out_empty_parts() {
        assert_eq!(
            SendPrompt::new("hi").body("r1"),
            json!({ "text": "hi", "requestId": "r1" })
        );
        let full = SendPrompt::new("hi")
            .with_images(vec![ImageInput::new("AAA", "image/png")])
            .with_from("guest")
            .with_share(ShareCounts::new(2, 1))
            .with_attachments(vec!["a1".into()]);
        assert_eq!(
            full.body("r1"),
            json!({ "text": "hi", "requestId": "r1", "images": [{ "data": "AAA", "mimeType": "image/png" }], "from": "guest", "share": { "view": 2, "edit": 1 }, "attachments": ["a1"] })
        );
    }

    #[test]
    fn snapshot_reads_the_flattened_status_and_ignores_new_fields() {
        let s: TurnSnapshot = serde_json::from_value(json!({
            "turnId": "t1", "sessionId": null, "startedAt": 5, "running": true, "prompt": "p", "text": "x",
            "pending": [{ "label": "bash", "elapsedMs": 12, "extra": 1 }], "future": true
        }))
        .expect("valid snapshot");
        assert_eq!(s.status.turn_id, "t1");
        assert_eq!(s.pending[0].label, "bash");
    }
}
