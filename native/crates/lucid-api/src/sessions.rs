// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `sessions` route family of `bridge.ts`. See `PORTING.md` for the methods it covers.
//!
//! Session list, search and load; session switch (`resume`, `new`) with the 409 refusal kept apart; delete,
//! archive and restore; the auto-archive policy; history export and import; managed attachments; Ask Lucid;
//! and the chat background.

use std::fmt::Write;

use reqwest::header::CONTENT_TYPE;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{ApiError, Client};

/// One session row. `live` and `spoke` carry the engine's live-state and fleet-lane fields, which this
/// family does not read yet.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SessionInfo {
    /// The session id.
    pub id: String,
    /// The title shown in lists.
    pub title: String,
    /// The model the session last used, when known.
    #[serde(default)]
    pub model: Option<String>,
    /// Last-updated time in epoch milliseconds.
    pub updated_at: f64,
    /// The number of user turns.
    pub turns: u32,
    /// `kg-ingest` for throwaway ingest sessions, `chat` otherwise; absent on older engines.
    #[serde(default)]
    pub kind: Option<String>,
    /// Live state (`withLiveState`, ADR-0404). Not typed yet.
    #[serde(default)]
    pub live: Option<Value>,
    /// Fleet-lane owner, when the session belongs to a lane. Not typed yet.
    #[serde(default)]
    pub spoke: Option<Value>,
    /// True for a session in the archive.
    #[serde(default)]
    pub archived: bool,
    /// True for a session imported from a history export.
    #[serde(default)]
    pub imported: bool,
}

/// The `/api/sessions` answer.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SessionList {
    /// The chat sessions.
    pub sessions: Vec<SessionInfo>,
    /// The throwaway ingest sessions.
    #[serde(default)]
    pub ingest: Vec<SessionInfo>,
    /// Fleet-lane sessions left out when `spokes` was not asked for.
    #[serde(default)]
    pub hidden_spokes: Option<u32>,
    /// Archived session count.
    #[serde(default)]
    pub archived: Option<u32>,
}

/// One search hit: a session row plus its snippet.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SearchHit {
    /// The session row.
    #[serde(flatten)]
    pub session: SessionInfo,
    /// The matching text, when the engine sent one.
    #[serde(default)]
    pub snippet: Option<String>,
}

/// The `data` of `/api/sessions`.
#[derive(Deserialize)]
#[serde(untagged)]
enum ListWire {
    List(SessionList),
    // An engine older than P-KG-INGEST.1b sent the bare array of chats.
    Bare(Vec<SessionInfo>),
}

/// The envelope of `/api/sessions`.
#[derive(Deserialize)]
struct ListEnvelope {
    data: Option<ListWire>,
}

/// The `/api/sessions/search` answer.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SessionSearch {
    /// The hits.
    pub hits: Vec<SearchHit>,
    /// The total match count.
    pub total: u32,
    /// Fleet-lane sessions left out of the search.
    #[serde(default)]
    pub hidden_spokes: Option<u32>,
}

/// One transcript message.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct Message {
    /// `user` or `assistant`.
    pub role: String,
    /// The message text.
    pub text: String,
    /// 1-based ordinal of a user message.
    #[serde(default)]
    pub turn: Option<u32>,
    /// A line of LUCID's that stands in front of this message (the agent's process was replaced).
    #[serde(default)]
    pub note: Option<String>,
}

/// A transcript page (`/api/session?id=`). `limit` 0 means the whole transcript.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct SessionPage {
    /// The messages in the page, oldest first.
    pub messages: Vec<Message>,
    /// The message count of the whole transcript.
    pub total: u32,
    /// The user-message count of the whole transcript.
    #[serde(default, rename = "userTotal")]
    pub user_total: Option<u32>,
    /// Recorded agent activity per user turn (`RestoredTurn`), opaque to this client.
    #[serde(default)]
    pub steps: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum PageWire {
    Page(SessionPage),
    // An engine older than P-PERF.4 sent the bare array.
    Bare(Vec<Message>),
}

/// The Main busy state (`/api/session/busy`).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SessionBusy {
    /// Why a switch would be refused, or `None` when Main is free.
    pub busy: Option<String>,
    /// The session Main has open.
    pub session_id: Option<String>,
}

/// Where a fleet lane holds the session a switch asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    /// The lane's id.
    pub lane_id: String,
    /// The lane's display name (empty when unknown).
    pub name: String,
}

/// The outcome of a session switch (`resumeSession`, `newSession`).
///
/// `bridge.ts` returns this shape for every answer; a 409 is never a completed switch.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SessionSwitch {
    /// The engine answered with a 2xx status.
    Switched,
    /// A live fleet lane holds the session. No flag overrides this; the caller attaches to the lane instead.
    Held(Held),
    /// Main is busy. Retry with `force` to stop its work.
    Busy {
        /// The reason the engine gave (`Main is busy` when it sent none).
        busy: String,
        /// The session Main has open, when the engine sent it.
        session_id: Option<String>,
    },
    /// Any other non-2xx answer.
    Failed,
}

/// A `{ ok, error }` answer from a mutating route.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct OkReply {
    /// Whether the change happened.
    pub ok: bool,
    /// Why it did not, when `ok` is false.
    #[serde(default)]
    pub error: Option<String>,
}

/// The result of `/api/session/archive`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct MoveResult {
    /// Whether the session moved.
    pub ok: bool,
    /// Why it did not.
    #[serde(default)]
    pub error: Option<String>,
}

/// The result of `/api/session/restore`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RestoreResult {
    /// Whether the session is in the sessions folder now.
    pub ok: bool,
    /// Whether this call moved it back (false when it was already there).
    #[serde(default)]
    pub restored: bool,
    /// Why it could not be restored.
    #[serde(default)]
    pub error: Option<String>,
}

/// The `/api/sessions/archived` answer.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct ArchivedSessions {
    /// The archived sessions, at most 300.
    pub sessions: Vec<SessionInfo>,
}

/// The auto-archive rule.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ArchivePolicy {
    /// Whether the rule runs.
    pub auto: bool,
    /// Archive chat sessions idle for this many days.
    pub days: u32,
    /// Archive fleet-lane sessions idle for this many days.
    pub spoke_days: u32,
}

/// The result of one archive run.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct ArchiveRun {
    /// Sessions that matched the rule.
    pub candidates: u32,
    /// Sessions moved to the archive.
    pub archived: u32,
    /// Sessions skipped (open, or held by a lane).
    pub skipped: u32,
    /// Run time in epoch milliseconds.
    pub at: f64,
}

/// `/api/sessions/archive-policy`: the rule, what it would archive now, and the last run.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ArchivePolicyState {
    /// The current rule.
    pub policy: ArchivePolicy,
    /// How many sessions a run would archive now (a dry run).
    pub would_archive: u32,
    /// The last run, or `None` before the first.
    pub last_run: Option<ArchiveRun>,
}

/// Which history to export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[non_exhaustive]
pub enum ExportScope {
    /// Every session in the project.
    Project,
    /// The sessions of one fleet lane.
    #[serde(rename_all = "camelCase")]
    Lane {
        /// The lane id.
        lane_id: String,
    },
    /// Named sessions.
    Sessions {
        /// The session ids.
        ids: Vec<String>,
    },
}

/// `/api/sessions/transfer`: what can be exported or imported.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct HistoryTransferInfo {
    /// The project name.
    pub project: String,
    /// How many sessions the project has.
    pub sessions: u32,
    /// The fleet lanes and their session counts.
    pub lanes: Vec<LaneSessions>,
}

/// One fleet lane and its session count.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct LaneSessions {
    /// The lane id.
    pub id: String,
    /// The lane display name.
    pub name: String,
    /// How many sessions the lane ran.
    pub sessions: u32,
}

/// One per-session line of an export report.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct TransferLine {
    /// The session id.
    pub id: String,
    /// The session title (empty for a session with no messages).
    pub title: String,
    /// `exported`, `blocked` or `skipped`.
    pub status: String,
    /// Why the line is blocked or skipped.
    #[serde(default)]
    pub reason: Option<String>,
}

/// A session an import blocked or failed to write.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct TransferFailure {
    /// The session id.
    pub id: String,
    /// Why.
    pub reason: String,
}

/// The `/api/sessions/export` answer (`ExportResult`). A refusal is `ok: false` with `stage` and `error`.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct HistoryExport {
    /// Whether a history file was built.
    pub ok: bool,
    /// Why it was not.
    #[serde(default)]
    pub error: Option<String>,
    /// `marking`, `scanner`, `empty`, `size` or `ok`.
    pub stage: String,
    /// The history file's content.
    #[serde(default)]
    pub file: Option<String>,
    /// The download name.
    #[serde(default)]
    pub filename: Option<String>,
    /// SHA-256 of the payload.
    #[serde(default)]
    pub payload_sha256: Option<String>,
    /// How many sessions were exported.
    pub exported: u32,
    /// How many were blocked.
    pub blocked: u32,
    /// The per-session report.
    pub report: Vec<TransferLine>,
}

/// `file` is the whole exported history: only its length is printed.
impl std::fmt::Debug for HistoryExport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoryExport")
            .field("ok", &self.ok)
            .field("error", &self.error)
            .field("stage", &self.stage)
            .field("file_len", &self.file.as_ref().map(String::len))
            .field("filename", &self.filename)
            .field("payload_sha256", &self.payload_sha256)
            .field("exported", &self.exported)
            .field("blocked", &self.blocked)
            .field("report", &self.report)
            .finish()
    }
}

/// The `/api/sessions/import` answer (`ImportResult`). A refusal is `ok: false` with `stage` and `error`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct HistoryImport {
    /// Whether the file passed the gates.
    pub ok: bool,
    /// Why it did not.
    #[serde(default)]
    pub error: Option<String>,
    /// `size`, `ascii`, `parse`, `format`, `integrity`, `scanner` or `ok`.
    pub stage: String,
    /// Ids of the imported sessions.
    pub imported: Vec<String>,
    /// Ids of the sessions skipped.
    pub skipped: Vec<String>,
    /// Ids that collided with a different existing session.
    pub conflicts: Vec<String>,
    /// Sessions the scanner refused.
    pub blocked: Vec<TransferFailure>,
    /// Sessions that could not be written.
    pub failed: Vec<TransferFailure>,
    /// The exporting project.
    #[serde(default)]
    pub project: Option<String>,
    /// The export's marking label.
    #[serde(default)]
    pub marking: Option<String>,
    /// When the export was made (ISO 8601 UTC).
    #[serde(default)]
    pub created_at: Option<String>,
}

/// The `/api/sessions/ingest/clear` answer.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct IngestCleared {
    /// Whether the clear ran.
    pub ok: bool,
    /// How many ingest sessions were removed.
    pub cleared: u32,
}

/// The chat background mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ChatBgMode {
    /// No background.
    Off,
    /// A dimmed ambient image.
    Ambient,
    /// A flashlight-style reveal.
    Flashlight,
}

/// The chat background (`/api/chat-bg`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ChatBackground {
    /// The image, as the engine stores it.
    pub image: String,
    /// The mode.
    pub mode: ChatBgMode,
    /// The opacity, 0 to 1.
    pub opacity: f64,
}

/// A partial update to [`ChatBackground`]. Unset fields keep their value.
#[derive(Debug, Clone, Default, Serialize)]
#[non_exhaustive]
pub struct ChatBackgroundPatch {
    /// The new image.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// The new mode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<ChatBgMode>,
    /// The new opacity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
}

/// One turn of Ask Lucid history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct AskTurn {
    /// `user` or `lucid`.
    pub role: String,
    /// The turn text.
    pub text: String,
}

/// Ask Lucid's answer (`AskReplyView` in `ask_lucid_panel.ts`).
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct AskReply {
    /// Whether Lucid answered.
    pub ok: bool,
    /// The answer text.
    #[serde(default)]
    pub reply: Option<String>,
    /// Why it did not answer.
    #[serde(default)]
    pub error: Option<String>,
    /// What the security scan kept from the model (`screen`, `knowledge`, ...).
    #[serde(default)]
    pub withheld: Vec<String>,
    /// Everything else as sent: `actions`, `followups`, `picture`, `attached`, `seen`, `model`, `timing`.
    #[serde(flatten)]
    pub rest: serde_json::Map<String, Value>,
}

/// A staged attachment.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct StagedAttachment {
    /// The attachment id.
    pub id: String,
    /// The file name.
    pub name: String,
    /// The file extension.
    pub ext: String,
    /// The detected kind (`pdf`, `image`, `other`, ...).
    pub kind: String,
}

/// The `/api/attachments` answer: `ok` with the staged attachment, or a refusal with `error`.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct StageResult {
    /// Whether the file was staged.
    pub ok: bool,
    /// The staged attachment, when `ok`.
    #[serde(default)]
    pub attachment: Option<StagedAttachment>,
    /// Why it was refused, when not `ok`.
    #[serde(default)]
    pub error: Option<String>,
    /// True when managed policy blocked it.
    #[serde(default)]
    pub blocked: bool,
}

/// The `/api/attachments/describe` answer.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct AttachDescribe {
    /// Whether the lookup ran.
    pub ok: bool,
    /// The attachments that exist.
    #[serde(default)]
    pub attachments: Vec<StagedAttachment>,
    /// The ids that do not.
    #[serde(default)]
    pub missing: Vec<String>,
    /// Why it did not run.
    #[serde(default)]
    pub error: Option<String>,
}

/// The managed attachment policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AttachPolicy {
    /// Whether attachments are on.
    pub enabled: bool,
    /// Files per message.
    pub files: u32,
    /// Bytes per file.
    pub bytes: u64,
    /// Days a staged file is kept.
    pub retention_days: u32,
}

/// Percent-encode a query value (RFC 3986 unreserved characters pass through).
fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// The `{ data }` envelope of a JSON ask answer.
#[derive(Deserialize)]
struct Envelope {
    data: Option<AskReply>,
}

/// Whether an ask asks for the NDJSON stream (`stream: true`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Delivery {
    /// One JSON answer.
    Whole,
    /// `stream: true`, NDJSON phase and reply lines.
    Streamed,
}

/// Builds the ask body: `text` and `history`, the extras spread at the top level as `bridge.ts` does, and
/// `stream: true` for the streaming call.
fn ask_body(
    text: &str,
    history: &[AskTurn],
    extras: &impl Serialize,
    delivery: Delivery,
) -> Result<Value, ApiError> {
    let mut body = serde_json::json!({ "text": text, "history": history });
    if let (Value::Object(extra), Value::Object(b)) = (
        serde_json::to_value(extras).map_err(ApiError::Decode)?,
        &mut body,
    ) {
        b.extend(extra);
    }
    if let (Delivery::Streamed, Value::Object(b)) = (delivery, &mut body) {
        b.insert("stream".to_owned(), Value::Bool(true));
    }
    Ok(body)
}

/// One NDJSON line of an ask stream: a `phase` goes to `on_phase`, a `reply` is kept. Anything else is skipped.
fn ask_line(
    line: &[u8],
    on_phase: &mut impl FnMut(&str, Option<&str>),
    reply: &mut Option<AskReply>,
) {
    let Ok(mut v) = lucid_base::json::from_slice::<Value>(line) else {
        return;
    };
    match v.get("type").and_then(Value::as_str) {
        Some("phase") => {
            if let Some(phase) = v.get("phase").and_then(Value::as_str) {
                on_phase(phase, v.get("model").and_then(Value::as_str));
            }
        }
        Some("reply") => {
            if let Some(r) = v
                .get_mut("data")
                .and_then(|d| serde_json::from_value(d.take()).ok())
            {
                *reply = Some(r);
            }
        }
        _ => {}
    }
}

/// The 409 body of a session switch.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SwitchRefusal {
    #[serde(default)]
    busy: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    held_by: Option<HeldWire>,
}

#[derive(Deserialize)]
struct HeldWire {
    #[serde(rename = "laneId")]
    lane_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

impl Client {
    /// `GET /api/sessions`, with fleet-lane sessions when `spokes` is set.
    ///
    /// As `bridge.ts`: `None` on a 404 (the engine predates the route), a bare array answer is the chat list,
    /// and an answer without `data` on any other status is an empty list.
    ///
    /// # Errors
    ///
    /// [`ApiError::Transport`] when the engine cannot be reached; [`ApiError::Decode`] when the body is not
    /// the envelope.
    pub async fn sessions(&self, spokes: Lanes) -> Result<Option<SessionList>, ApiError> {
        let path = if spokes == Lanes::WithLanes {
            "/api/sessions?spokes=1"
        } else {
            "/api/sessions"
        };
        let res = self
            .get(path)
            .send()
            .await
            .map_err(ApiError::from_reqwest)?;
        if res.status().as_u16() == 404 {
            return Ok(None);
        }
        let bytes = res.bytes().await.map_err(ApiError::from_reqwest)?;
        let envelope: ListEnvelope =
            lucid_base::json::from_slice(&bytes).map_err(ApiError::from)?;
        let list = |sessions| SessionList {
            sessions,
            ingest: Vec::new(),
            hidden_spokes: None,
            archived: None,
        };
        Ok(Some(match envelope.data {
            Some(ListWire::List(l)) => l,
            Some(ListWire::Bare(sessions)) => list(sessions),
            None => list(Vec::new()),
        }))
    }

    /// `GET /api/sessions/search?q=`, with fleet-lane sessions when `spokes` is set.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn search_sessions(
        &self,
        q: &str,
        spokes: Lanes,
    ) -> Result<Option<SessionSearch>, ApiError> {
        let sp = if spokes == Lanes::WithLanes {
            "&spokes=1"
        } else {
            ""
        };
        self.get_data(&format!("/api/sessions/search?q={}{sp}", enc(q)))
            .await
    }

    /// `GET /api/session?id=&limit=`: the tail of a transcript, `limit` messages (0 for all).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn session_messages(
        &self,
        id: &str,
        limit: u32,
    ) -> Result<Option<SessionPage>, ApiError> {
        let page: Option<PageWire> = self
            .get_data(&format!("/api/session?id={}&limit={limit}", enc(id)))
            .await?;
        Ok(page.map(|p| match p {
            PageWire::Page(p) => p,
            PageWire::Bare(messages) => {
                let total = u32::try_from(messages.len()).unwrap_or(u32::MAX);
                SessionPage {
                    messages,
                    total,
                    user_total: None,
                    steps: Vec::new(),
                }
            }
        }))
    }

    /// `GET /api/session/busy`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn session_busy(&self) -> Result<Option<SessionBusy>, ApiError> {
        self.get_data("/api/session/busy").await
    }

    /// `POST /api/session/load`: open a session in Main. `force` stops Main's own work first.
    ///
    /// # Errors
    ///
    /// Transport errors only. Refusals are [`SessionSwitch`] values, as in `bridge.ts`.
    pub async fn resume_session(&self, id: &str, force: Force) -> Result<SessionSwitch, ApiError> {
        self.session_switch(
            "/api/session/load",
            &serde_json::json!({ "id": id, "force": force == Force::Stop }),
        )
        .await
    }

    /// `POST /api/newSession`: start a fresh session in Main. `force` stops Main's own work first.
    ///
    /// # Errors
    ///
    /// Transport errors only. Refusals are [`SessionSwitch`] values, as in `bridge.ts`.
    pub async fn new_session(&self, force: Force) -> Result<SessionSwitch, ApiError> {
        self.session_switch(
            "/api/newSession",
            &serde_json::json!({ "force": force == Force::Stop }),
        )
        .await
    }

    /// The `postSessionSwitch` reading of a switch route: 409 is a refusal (a lane hold or Main busy), any
    /// other 2xx is a switch, and any other status is a failure.
    async fn session_switch(&self, path: &str, body: &Value) -> Result<SessionSwitch, ApiError> {
        let res = self
            .post(path, body)?
            .send()
            .await
            .map_err(ApiError::from_reqwest)?;
        let status = res.status();
        let bytes = res.bytes().await.map_err(ApiError::from_reqwest)?;
        Ok(classify_switch(status.as_u16(), &bytes))
    }

    /// `POST /api/sessions/ingest/clear`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn clear_ingest_sessions(&self) -> Result<Option<IngestCleared>, ApiError> {
        self.post_data("/api/sessions/ingest/clear", &serde_json::json!({}))
            .await
    }

    /// `POST /api/session/delete`. A missing answer reads as `{ ok: false, error: "no response" }`, as in `bridge.ts`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn delete_session(&self, id: &str) -> Result<OkReply, ApiError> {
        let r: Option<OkReply> = self
            .post_data("/api/session/delete", &serde_json::json!({ "id": id }))
            .await?;
        Ok(r.unwrap_or(OkReply {
            ok: false,
            error: Some("no response".to_owned()),
        }))
    }

    /// `POST /api/session/archive`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn archive_session(&self, id: &str) -> Result<Option<MoveResult>, ApiError> {
        self.post_data("/api/session/archive", &serde_json::json!({ "id": id }))
            .await
    }

    /// `POST /api/session/restore`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn restore_session(&self, id: &str) -> Result<Option<RestoreResult>, ApiError> {
        self.post_data("/api/session/restore", &serde_json::json!({ "id": id }))
            .await
    }

    /// `GET /api/sessions/archived`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn archived_sessions(&self) -> Result<Option<ArchivedSessions>, ApiError> {
        self.get_data("/api/sessions/archived").await
    }

    /// `GET /api/sessions/archive-policy`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn archive_policy(&self) -> Result<Option<ArchivePolicyState>, ApiError> {
        self.get_data("/api/sessions/archive-policy").await
    }

    /// `POST /api/sessions/archive-policy`: set the rule, then read the state back.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn set_archive_policy(
        &self,
        policy: &ArchivePolicy,
    ) -> Result<Option<ArchivePolicyState>, ApiError> {
        self.post_data("/api/sessions/archive-policy", policy).await
    }

    /// `POST /api/sessions/archive-now`: run the rule once.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn archive_now(&self) -> Result<Option<ArchiveRun>, ApiError> {
        self.post_data("/api/sessions/archive-now", &serde_json::json!({}))
            .await
    }

    /// `GET /api/sessions/transfer`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn history_transfer_info(&self) -> Result<Option<HistoryTransferInfo>, ApiError> {
        self.get_data("/api/sessions/transfer").await
    }

    /// `POST /api/sessions/export`. `marking` and `include_images` are sent as given.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn export_history(
        &self,
        scope: &ExportScope,
        marking: Option<&str>,
        include_images: Images,
    ) -> Result<Option<HistoryExport>, ApiError> {
        self.post_data(
            "/api/sessions/export",
            &serde_json::json!({ "scope": scope, "marking": marking, "includeImages": include_images == Images::Include }),
        )
        .await
    }

    /// `POST /api/sessions/import` with the exported file's content.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn import_history(&self, file: &str) -> Result<Option<HistoryImport>, ApiError> {
        self.post_data("/api/sessions/import", &serde_json::json!({ "file": file }))
            .await
    }

    /// `GET /api/chat-bg`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn chat_background(&self) -> Result<Option<ChatBackground>, ApiError> {
        self.get_data("/api/chat-bg").await
    }

    /// `POST /api/chat-bg`: change the background; unset fields keep their value.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn set_chat_background(
        &self,
        patch: &ChatBackgroundPatch,
    ) -> Result<Option<ChatBackground>, ApiError> {
        self.post_data("/api/chat-bg", patch).await
    }

    /// `POST /api/attachments`: stage one file. `file` is the payload the renderer sends.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn attachment_stage(
        &self,
        file: &impl Serialize,
    ) -> Result<Option<StageResult>, ApiError> {
        self.post_data("/api/attachments", file).await
    }

    /// `POST /api/attachments/remove`. `false` when the engine did not confirm the removal.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn attachment_remove(&self, id: &str) -> Result<bool, ApiError> {
        #[derive(Deserialize)]
        struct Removed {
            removed: bool,
        }
        let r: Option<Removed> = self
            .post_data("/api/attachments/remove", &serde_json::json!({ "id": id }))
            .await?;
        Ok(r.is_some_and(|r| r.removed))
    }

    /// `POST /api/attachments/describe`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn attachment_describe(
        &self,
        ids: &[String],
    ) -> Result<Option<AttachDescribe>, ApiError> {
        self.post_data(
            "/api/attachments/describe",
            &serde_json::json!({ "ids": ids }),
        )
        .await
    }

    /// `GET /api/attachments/policy`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn attachment_policy(&self) -> Result<Option<AttachPolicy>, ApiError> {
        self.get_data("/api/attachments/policy").await
    }

    /// `POST /api/ask-lucid`: one Ask Lucid turn, without progress lines.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn ask_lucid(
        &self,
        text: &str,
        history: &[AskTurn],
        extras: &impl Serialize,
    ) -> Result<Option<AskReply>, ApiError> {
        self.post_data(
            "/api/ask-lucid",
            &ask_body(text, history, extras, Delivery::Whole)?,
        )
        .await
    }

    /// `askLucidStream`: `POST /api/ask-lucid` with `stream: true`. `on_phase` gets each `phase` line with its
    /// optional `model`. A JSON answer is read as `{ data }`; an NDJSON answer yields its `reply` line.
    ///
    /// Returns `Ok(None)` for an unreachable engine, a non-2xx status, a broken stream or no reply, as the
    /// bridge does (`catch` to `null`). Use [`Client::ask_lucid`] to see the engine's `error`.
    ///
    /// # Errors
    ///
    /// [`ApiError::Decode`] only when the request body cannot be serialized.
    pub async fn ask_lucid_stream(
        &self,
        text: &str,
        history: &[AskTurn],
        extras: &impl Serialize,
        mut on_phase: impl FnMut(&str, Option<&str>),
    ) -> Result<Option<AskReply>, ApiError> {
        let body = ask_body(text, history, extras, Delivery::Streamed)?;
        let Ok(mut res) = self.post("/api/ask-lucid", &body)?.send().await else {
            return Ok(None);
        };
        if !res.status().is_success() {
            return Ok(None);
        }
        let is_json = res
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|c| c.contains("application/json"));
        if is_json {
            let Ok(bytes) = res.bytes().await else {
                return Ok(None);
            };
            return Ok(lucid_base::json::from_slice::<Envelope>(&bytes)
                .ok()
                .and_then(|e| e.data));
        }
        let mut buf: Vec<u8> = Vec::new();
        let mut reply = None;
        loop {
            let chunk = match res.chunk().await {
                Ok(Some(c)) => c,
                Ok(None) => break,
                Err(_) => return Ok(None),
            };
            buf.extend_from_slice(&chunk);
            while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buf.drain(..=pos).collect();
                ask_line(&line, &mut on_phase, &mut reply);
            }
        }
        // The last line may arrive without its newline.
        ask_line(&buf, &mut on_phase, &mut reply);
        Ok(reply)
    }

    /// `POST /api/ask-lucid/warm`: warm the model ahead of the first question.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn ask_lucid_warm(&self) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/ask-lucid/warm", &serde_json::json!({}))
            .await
    }
}

/// Whether a session list includes fleet-lane sessions (`spokes=1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Lanes {
    /// Main's chat sessions only.
    MainOnly,
    /// Also the sessions of live fleet lanes.
    WithLanes,
}

/// Whether a switch stops Main's running work first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Force {
    /// Refuse while Main is busy.
    Refuse,
    /// Stop Main's work, then switch. Never overrides a lane hold.
    Stop,
}

/// Whether an export includes embedded images.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Images {
    /// Leave images out.
    Omit,
    /// Embed images.
    Include,
}

/// Reads a switch answer as `postSessionSwitch` does: 409 with `heldBy.laneId` is a lane hold, 409 otherwise
/// is Main busy, any other 2xx is a switch, and anything else is a failure.
fn classify_switch(status: u16, body: &[u8]) -> SessionSwitch {
    if status != 409 {
        return if (200..300).contains(&status) {
            SessionSwitch::Switched
        } else {
            SessionSwitch::Failed
        };
    }
    let r: SwitchRefusal = lucid_base::json::from_slice(body).unwrap_or(SwitchRefusal {
        busy: None,
        session_id: None,
        held_by: None,
    });
    match r.held_by {
        Some(HeldWire {
            lane_id: Some(lane_id),
            name,
        }) => SessionSwitch::Held(Held {
            lane_id,
            name: name.unwrap_or_default(),
        }),
        _ => SessionSwitch::Busy {
            busy: r
                .busy
                .filter(|b| !b.is_empty())
                .unwrap_or_else(|| "Main is busy".to_owned()),
            session_id: r.session_id.filter(|s| !s.is_empty()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_history_export_is_never_printed() {
        let export: HistoryExport = serde_json::from_value(json!({
            "ok": true, "stage": "ok", "file": "SECRET-SESSION-TEXT", "filename": "a.json",
            "exported": 1, "blocked": 0, "report": []
        }))
        .unwrap();
        let printed = format!("{export:?}");
        assert!(!printed.contains("SECRET-SESSION-TEXT"), "{printed}");
        assert!(printed.contains("file_len: Some(19)"), "{printed}");
    }

    #[test]
    fn lane_hold_409_is_held_not_busy() {
        let body = json!({ "ok": false, "heldBy": { "laneId": "L1", "name": "Lane one" } });
        let got = classify_switch(409, body.to_string().as_bytes());
        assert_eq!(
            got,
            SessionSwitch::Held(Held {
                lane_id: "L1".into(),
                name: "Lane one".into()
            })
        );
    }

    #[test]
    fn busy_409_defaults_reason_and_keeps_session_id() {
        let got = classify_switch(409, br#"{"ok":false,"sessionId":"cur"}"#);
        assert_eq!(
            got,
            SessionSwitch::Busy {
                busy: "Main is busy".into(),
                session_id: Some("cur".into())
            }
        );
    }

    #[test]
    fn unparseable_409_is_busy_not_a_switch() {
        assert!(matches!(
            classify_switch(409, b"<html>"),
            SessionSwitch::Busy { .. }
        ));
    }

    #[test]
    fn two_xx_switches_and_other_statuses_fail() {
        assert_eq!(classify_switch(200, b"{}"), SessionSwitch::Switched);
        assert_eq!(classify_switch(500, b"{}"), SessionSwitch::Failed);
    }

    #[test]
    fn export_scope_wire_shape() {
        let v = serde_json::to_value(ExportScope::Lane {
            lane_id: "L1".into(),
        })
        .expect("json");
        assert_eq!(v, json!({ "kind": "lane", "laneId": "L1" }));
    }

    #[test]
    fn bare_array_page_is_wrapped() {
        let p: PageWire =
            serde_json::from_value(json!([{ "role": "user", "text": "hi" }])).expect("page");
        let PageWire::Bare(m) = p else {
            panic!("not bare")
        };
        assert_eq!(m[0].text, "hi");
    }

    #[test]
    fn enc_escapes_reserved_bytes() {
        assert_eq!(enc("a b&c"), "a%20b%26c");
    }
}
