// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `voice` route family of `bridge.ts`: voice settings and voice lists, the TTS and STT calls, portable voice
//! endpoints, the managed offline Whisper lifecycle, and the Meetings panel (`/api/meetings*`).
//!
//! Every method is a plain `getData`/`post` in `bridge.ts`, so each one maps to [`Client::get_data`] or
//! [`Client::post_data`] (or to a query-string read for the two GETs that take parameters). None checks the HTTP
//! status: the envelope decides, as in the original. Audio travels as base64 text in JSON both ways and is never
//! decoded here.

use std::collections::HashMap;
use std::fmt::{self, Write as _};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::{ApiError, Client};

/// The speech-to-text engine (`sttProvider`). Unknown values from a newer engine read as [`SttProvider::Unknown`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum SttProvider {
    /// `ElevenLabs` Scribe (cloud).
    Elevenlabs,
    /// The offline OpenAI-compatible Whisper server.
    Whisper,
    /// The whistle engine.
    Whistle,
    /// An engine this client does not know. Sent back as `unknown`, which the engine refuses; never a panic.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// A text-to-speech engine (`ttsProvider`, `TtsEngineView.id`). The engine also names `dots-tts` on the voice list
/// route, which the TypeScript `VoiceListView.provider` type omits; the Rust type accepts it. Unknown values read as
/// [`TtsProvider::Unknown`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum TtsProvider {
    /// `ElevenLabs` (cloud).
    Elevenlabs,
    /// `OpenAI` speech (cloud).
    OpenaiTts,
    /// Local Kokoro-style server.
    LocalTts,
    /// The self-hosted dots.tts service on the DGX.
    DotsTts,
    /// An engine this client does not know. Sent back as `unknown`, which the engine refuses; never a panic.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// `GET /api/voice-settings`'s `data` (`VoiceSettingsView`): the STT and TTS configuration. Fields the engine omits
/// read as their default.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct VoiceSettingsView {
    /// The speech-to-text engine.
    pub stt_provider: SttProvider,
    /// The STT server URL (used by the whisper engine).
    pub stt_url: String,
    /// Base URL of the self-hosted dots.tts service (an SSH forward or proxy of the DGX's `:8084`).
    pub dots_tts_url: Option<String>,
    /// Speak a short model-written digest instead of the verbatim reply (slow-engine mode).
    pub tts_digest: Option<bool>,
    /// The text-to-speech engine.
    pub tts_provider: TtsProvider,
    /// The voice chosen for `ttsProvider`; the store keeps one per engine.
    #[serde(default)]
    pub tts_voice: String,
    /// Favorite voice ids.
    #[serde(default)]
    pub tts_voice_favorites: Vec<String>,
    /// Read every assistant reply aloud as it streams. Opt-in; off by default.
    #[serde(default)]
    pub tts_auto_speak: bool,
    /// Hands-free turn-taking: the reply ends, the mic opens, a silence sends. Needs `ttsAutoSpeak`.
    #[serde(default)]
    pub tts_conversation: bool,
    /// The user set the read-aloud flags themselves; the LUCID Agent stage never turns them on.
    pub tts_read_aloud_chosen: Option<bool>,
}

/// One `POST /api/voice-settings` (`Partial<VoiceSettingsView>`). Only the fields set are sent.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSettingsPatch {
    /// The speech-to-text engine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stt_provider: Option<SttProvider>,
    /// The STT server URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stt_url: Option<String>,
    /// The dots.tts base URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dots_tts_url: Option<String>,
    /// Speak a digest instead of the verbatim reply.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tts_digest: Option<bool>,
    /// The text-to-speech engine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tts_provider: Option<TtsProvider>,
    /// The voice chosen for the current engine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tts_voice: Option<String>,
    /// The favorite voice ids.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tts_voice_favorites: Option<Vec<String>>,
    /// Read every assistant reply aloud.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tts_auto_speak: Option<bool>,
    /// Hands-free turn-taking.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tts_conversation: Option<bool>,
    /// The user's own read-aloud choice (sent as `true` on every user click; the engine never clears it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tts_read_aloud_chosen: Option<bool>,
}

impl VoiceSettingsPatch {
    /// A patch that changes nothing; set the fields you mean to send.
    pub fn new() -> Self {
        Self::default()
    }
}

/// One voice of an `ElevenLabs` or `dots.tts` list (`ElevenVoiceView`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ElevenVoiceView {
    /// The voice id the speech call takes.
    pub voice_id: String,
    /// The display name.
    pub name: String,
    /// The provider's category, when it has one.
    pub category: Option<String>,
    /// The provider's description, when it has one.
    pub description: Option<String>,
    /// Free-form labels (accent, age, use case).
    pub labels: Option<HashMap<String, serde_json::Value>>,
}

/// One engine's live readiness (`TtsEngineView`). `reason` is empty when `ready`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TtsEngineView {
    /// The engine.
    pub id: TtsProvider,
    /// The display label.
    pub label: String,
    /// One line about the engine.
    pub blurb: String,
    /// The engine sends the text to a cloud service.
    pub cloud: bool,
    /// The environment variable that holds its key, if any.
    pub key_env: Option<String>,
    /// The engine can list its voices live.
    pub live_list: bool,
    /// The engine can speak now.
    pub ready: bool,
    /// What the user has to do when not ready; empty when ready.
    pub reason: String,
}

/// `GET /api/voices`'s `data` (`VoiceListView`): the voice list for one engine plus the picker's context.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct VoiceListView {
    /// The engine the list is for.
    pub provider: TtsProvider,
    /// Every engine with its live readiness.
    pub engines: Vec<TtsEngineView>,
    /// The voices of `provider`.
    pub voices: Vec<ElevenVoiceView>,
    /// Favorite voice ids.
    pub favorites: Vec<String>,
    /// The selected voice id.
    pub selected: String,
    /// Read every assistant reply aloud.
    pub auto_speak: bool,
    /// Hands-free turn-taking.
    pub conversation: bool,
    /// Why the list is empty or partial, when the engine has a reason.
    pub note: Option<String>,
}

/// One imported portable endpoint (`VoiceEndpointView`, the lucid-voice-endpoint contract after validation).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct VoiceEndpointView {
    /// The endpoint id.
    pub id: String,
    /// The label the user sees.
    pub label: String,
    /// The endpoint URL.
    pub url: String,
    /// The model the endpoint serves.
    pub model: Option<String>,
    /// How to reach the endpoint, when it is not a plain URL.
    pub transport: Option<VoiceEndpointTransport>,
    /// When the endpoint was exported (the engine's timestamp, milliseconds).
    pub exported_at: Option<f64>,
    /// Where the endpoint was imported from.
    pub source: Option<String>,
}

/// How a [`VoiceEndpointView`] is reached (`VoiceEndpointView.transport`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct VoiceEndpointTransport {
    /// The transport kind (an open string set).
    pub kind: String,
    /// The command to run to open the transport, when there is one.
    pub command: Option<String>,
    /// A note for the user.
    pub note: Option<String>,
}

/// A handoff file the engine refused (`VoiceEndpointListView.rejects`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct VoiceEndpointReject {
    /// The file name.
    pub file: String,
    /// Why it was refused.
    pub reason: String,
}

/// `GET /api/voice/endpoints`'s `data` (`VoiceEndpointListView`). The engine scans the handoff mailbox first.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct VoiceEndpointListView {
    /// The endpoints.
    pub endpoints: Vec<VoiceEndpointView>,
    /// The id of the active endpoint, empty when none.
    pub active: String,
    /// The handoff mailbox directory.
    pub handoff_dir: String,
    /// How many endpoints this scan imported.
    pub imported: u64,
    /// The files this scan refused.
    pub rejects: Vec<VoiceEndpointReject>,
}

/// `POST /api/voice/endpoints/import`'s `data`: the endpoints after a manual import. The inline type in
/// `bridge.ts` has no name there; this is it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct VoiceEndpointImport {
    /// The endpoints after the import.
    pub endpoints: Vec<VoiceEndpointView>,
    /// The active endpoint id.
    pub active: String,
    /// The id of the endpoint just imported.
    pub imported: Option<String>,
}

/// `POST /api/voice/endpoints/activate`'s `data`. The inline type in `bridge.ts` has no name there; this is it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct VoiceEndpointActivation {
    /// The endpoints.
    pub endpoints: Vec<VoiceEndpointView>,
    /// The active endpoint id.
    pub active: String,
    /// The URL the speaking engine now uses.
    pub url: Option<String>,
}

/// `POST /api/voice/endpoints/remove`'s `data`. The inline type in `bridge.ts` has no name there; this is it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct VoiceEndpointRemoval {
    /// The endpoints after the removal.
    pub endpoints: Vec<VoiceEndpointView>,
    /// The active endpoint id.
    pub active: String,
}

/// `POST /api/transcribe`'s `data`: the transcript of one clip. The inline type in `bridge.ts` has no name there.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct Transcript {
    /// The transcribed text. It is ordinary user input once the user sends it.
    pub text: String,
    /// Why the text is empty or partial, when the engine has a reason.
    pub note: Option<String>,
}

/// `POST /api/voice/digest`'s `data`: the spoken digest of a reply. An empty digest means speak the text verbatim.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct VoiceDigest {
    /// The digest, empty when none was made.
    pub digest: String,
    /// Why the digest is empty, when the engine failed soft. The `bridge.ts` type omits it.
    pub note: Option<String>,
}

/// The phase of a managed Whisper install (`WhisperStatusView.install.phase`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum InstallPhase {
    /// Nothing running.
    Idle,
    /// Downloading the model.
    Downloading,
    /// Starting the server.
    Starting,
    /// Finished.
    Done,
    /// Failed; see the install's reason.
    Error,
    /// A phase this client does not know.
    #[serde(other)]
    Unknown,
}

/// The install in progress or last attempted (`WhisperStatusView.install`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct WhisperInstall {
    /// An install is running.
    pub active: bool,
    /// The tier being installed.
    pub tier: Option<String>,
    /// Progress, 0 to 1.
    pub fraction: f64,
    /// The phase.
    pub phase: InstallPhase,
    /// Why it failed, when it did.
    pub reason: Option<String>,
}

/// One Whisper model tier (`WhisperTierView`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct WhisperTierView {
    /// The tier id, for example `tiny`.
    pub tier: String,
    /// The display label.
    pub label: String,
    /// The machine can run this tier.
    pub runnable: bool,
    /// The weights are on disk.
    pub installed: bool,
    /// The tier is installable through the picker (medium and large are remove-only).
    pub offered: bool,
    /// Why the tier is grayed out, when it is.
    pub reason: String,
    /// The approximate download size in MB.
    #[serde(rename = "approxMB")]
    pub approx_mb: f64,
    /// The real installed size in MB, when installed.
    #[serde(rename = "diskMB")]
    pub disk_mb: Option<f64>,
}

/// `GET /api/whisper/status`'s `data` (`WhisperStatusView`): the managed offline Whisper state.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct WhisperStatusView {
    /// The hardware can run Whisper at all.
    pub capable: bool,
    /// The tier the machine should use.
    pub recommended: Option<String>,
    /// One line about the state.
    pub summary: String,
    /// The tier used when nothing is picked.
    pub default_tier: Option<String>,
    /// The `whisper-server` binary is present.
    pub bin_available: bool,
    /// What to do when it is not.
    pub bin_hint: String,
    /// A server is running.
    pub running: bool,
    /// The port the server listens on.
    pub port: u16,
    /// The tier the running server uses.
    pub active_tier: Option<String>,
    /// The URL the STT engine calls, when a server runs.
    pub serve_url: Option<String>,
    /// Every tier.
    pub tiers: Vec<WhisperTierView>,
    /// The install state.
    pub install: WhisperInstall,
}

/// The reply of `install`, `start`, `stop` and `remove` (`WhisperActionView`). A refusal arrives here as `ok: false`
/// with `reason`, not as an error.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct WhisperActionView {
    /// The action succeeded.
    pub ok: bool,
    /// The tier acted on.
    pub tier: Option<String>,
    /// Why it failed, when it did.
    pub reason: Option<String>,
}

/// `POST /api/tts/speak`'s `data`: the audio of the text, or the reason there is none.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Speech {
    /// The audio, base64. `None` when nothing could be spoken; then `note` says why.
    pub audio_b64: Option<String>,
    /// The audio's MIME type.
    pub mime: String,
    /// Why there is no audio, or empty.
    #[serde(default)]
    pub note: String,
    /// The CUI lockdown refused the call before any text left. Absent means not blocked.
    #[serde(default)]
    pub blocked: bool,
}

/// `GET /api/meetings`'s query (`meetings(query?)`). An unset field is left out of the query string.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MeetingsQuery {
    /// The page size; the engine defaults to 50.
    pub limit: Option<u32>,
    /// The page offset; the engine defaults to 0.
    pub offset: Option<u32>,
    /// A search string; an empty one is left out.
    pub q: Option<String>,
}

/// One meeting row of the list (`MeetingRow`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct MeetingRow {
    /// The meeting's file name; the id for the detail call.
    pub filename: String,
    /// The meeting date.
    pub date: String,
    /// The app that recorded it.
    pub app: String,
    /// The title.
    pub title: String,
    /// The duration, when known.
    pub duration: Option<String>,
    /// How many action items it has.
    pub todos: u64,
    /// It has a video.
    pub has_video: bool,
}

/// The next calendar event, when the Hub has one inside its lead window (`UpcomingEvent`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct UpcomingEvent {
    /// The event subject.
    pub subject: String,
    /// The start time.
    pub start: String,
}

/// One action item (`TodoRow` in `meetings_hub.ts`, exported to the renderer as `MeetingTodoView`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct MeetingTodoView {
    /// The Hub's content-addressed id; marking it done is idempotent.
    pub id: String,
    /// The action item's text.
    pub todo: String,
    /// The date of the meeting it came from.
    pub meeting_date: String,
    /// The app of that meeting.
    pub app: String,
    /// The meeting's file name.
    pub meeting_file: String,
    /// It is done.
    pub done: bool,
}

/// `GET /api/meetings`'s `data` (`MeetingsView`): everything one Meetings panel paint needs.
///
/// `installed` false means the Hub is not running; `paired` false means this IDE holds no bearer yet. `locked` true
/// means the rows are metadata only, not "no meetings". `open_todos` `None` means the Hub's open list could not be
/// read, so it is unknown whether any action item is done.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct MeetingsView {
    /// The Hub is running.
    pub installed: bool,
    /// This IDE holds a pairing bearer.
    pub paired: bool,
    /// The rows are metadata only (CUI lockdown).
    pub locked: bool,
    /// The total number of meetings.
    pub total: u64,
    /// The page size used.
    pub limit: u64,
    /// The page offset used.
    pub offset: u64,
    /// The rows of this page.
    pub rows: Vec<MeetingRow>,
    /// The open action items, or `None` when they could not be read.
    pub open_todos: Option<Vec<MeetingTodoView>>,
    /// The next calendar event, when one is near.
    pub upcoming: Option<UpcomingEvent>,
    /// The error to show, if any.
    pub error: Option<String>,
    /// The validated Hub origin the panel links to; `None` when the configured URL was refused.
    pub dashboard_url: Option<String>,
}

/// One decrypted meeting (`MeetingDetail` in `meetings_hub.ts`, exported to the renderer as `MeetingDetailView`).
/// The transcript is deliberately not carried.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct MeetingDetailView {
    /// The meeting's file name.
    pub filename: String,
    /// The app that recorded it.
    pub app: String,
    /// The title.
    pub title: String,
    /// The start time.
    pub start: String,
    /// The end time.
    pub end: String,
    /// The Hub's markdown notes (`## Summary`, `## Action Items`, `## Decisions`).
    pub notes: String,
    /// The extracted action items, as text.
    pub todos: Vec<String>,
    /// It has a video.
    pub has_video: bool,
}

/// `GET /api/meetings/detail`'s `data`: the detail reply. The inline type in `bridge.ts` has no name there.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct MeetingDetailReply {
    /// The read succeeded.
    pub ok: bool,
    /// The rows are locked; `meeting` is then `None`.
    pub locked: bool,
    /// The meeting, when it could be read.
    pub meeting: Option<MeetingDetailView>,
    /// The error to show, if any.
    pub error: Option<String>,
}

/// `POST /api/meetings/todo`'s `data`: the action item after marking it. The inline type in `bridge.ts` has no name.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct MeetingTodoReply {
    /// The mark succeeded.
    pub ok: bool,
    /// The item, when the Hub returned it.
    pub todo: Option<MeetingTodoView>,
    /// The error to show, if any.
    pub error: Option<String>,
}

/// `POST /api/meetings/pair`'s `data`. The token is returned exactly once, for the renderer to store in the vault at
/// `vault_ref`. [`fmt::Debug`] never prints it.
#[derive(Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct MeetingsPairReply {
    /// The pairing succeeded.
    pub ok: bool,
    /// The error to show, if any.
    pub error: Option<String>,
    /// The bearer token. Empty when pairing failed.
    #[serde(default)]
    pub token: String,
    /// Where the renderer stores the token.
    pub vault_ref: String,
}

impl fmt::Debug for MeetingsPairReply {
    /// Never prints the token.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MeetingsPairReply")
            .field("ok", &self.ok)
            .field("error", &self.error)
            .field("token", &"<redacted>")
            .field("vault_ref", &self.vault_ref)
            .finish()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TranscribeBody<'a> {
    audio_b64: &'a str,
    mime: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SpeakBody<'a> {
    text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    voice_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<&'a str>,
}

#[derive(Serialize)]
struct TextBody<'a> {
    text: &'a str,
}

#[derive(Serialize)]
struct IdBody<'a> {
    id: &'a str,
}

#[derive(Serialize)]
struct ImportBody<'a> {
    json: &'a str,
}

#[derive(Serialize)]
struct TierBody<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    tier: Option<&'a str>,
}

#[derive(Serialize)]
struct TodoBody<'a> {
    id: &'a str,
    done: bool,
}

#[derive(Serialize)]
struct PairBody<'a> {
    code: &'a str,
}

#[derive(Serialize)]
struct EmptyBody {}

/// Percent-encode one query value (RFC 3986 unreserved bytes pass; everything else is `%XX`). The crate's reqwest
/// build has no `query` feature, so the query string is built here.
fn encode_query_value(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for b in v.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// `path` with `pairs` appended as a query string (`?k=v&...`), or `path` alone when there are none.
fn with_query(path: &str, pairs: &[(&str, &str)]) -> String {
    if pairs.is_empty() {
        return path.to_owned();
    }
    let qs: Vec<String> = pairs
        .iter()
        .map(|(k, v)| format!("{k}={}", encode_query_value(v)))
        .collect();
    format!("{path}?{}", qs.join("&"))
}

/// `GET` a path with query pairs, then the envelope's `data`.
async fn get_query<T: DeserializeOwned>(
    client: &Client,
    path: &str,
    pairs: &[(&str, &str)],
) -> Result<Option<T>, ApiError> {
    client.get_data(&with_query(path, pairs)).await
}

impl Client {
    /// The voice settings (`voiceSettings`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn voice_settings(&self) -> Result<Option<VoiceSettingsView>, ApiError> {
        self.get_data("/api/voice-settings").await
    }

    /// Apply `patch` and get the settings back (`setVoiceSettings`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`]. Sending [`SttProvider::Unknown`] or [`TtsProvider::Unknown`] fails to serialize.
    pub async fn set_voice_settings(
        &self,
        patch: &VoiceSettingsPatch,
    ) -> Result<Option<VoiceSettingsView>, ApiError> {
        self.post_data("/api/voice-settings", patch).await
    }

    /// The voice list for `provider`, or for the engine selected in settings when `None` or empty (`voices`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn voices(&self, provider: Option<&str>) -> Result<Option<VoiceListView>, ApiError> {
        let pairs: Vec<(&str, &str)> = provider
            .filter(|p| !p.is_empty())
            .map(|p| vec![("provider", p)])
            .unwrap_or_default();
        get_query(self, "/api/voices", &pairs).await
    }

    /// Transcribe one recorded clip. `audio_b64` is the clip, base64; `language` is optional (`transcribe`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn transcribe(
        &self,
        audio_b64: &str,
        mime: &str,
        language: Option<&str>,
    ) -> Result<Option<Transcript>, ApiError> {
        self.post_data(
            "/api/transcribe",
            &TranscribeBody {
                audio_b64,
                mime,
                language,
            },
        )
        .await
    }

    /// Compress a settled reply into a short spoken digest (`voiceDigest`). An empty digest means speak verbatim.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn voice_digest(&self, text: &str) -> Result<Option<VoiceDigest>, ApiError> {
        self.post_data("/api/voice/digest", &TextBody { text })
            .await
    }

    /// The imported voice endpoints; the engine scans the handoff mailbox first (`voiceEndpoints`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn voice_endpoints(&self) -> Result<Option<VoiceEndpointListView>, ApiError> {
        self.get_data("/api/voice/endpoints").await
    }

    /// Import an exported endpoint from its raw JSON text, the manual-upload fallback (`voiceEndpointImport`).
    /// A file that is not a valid endpoint answers `{ ok: false, error }` with no data, which reads as `None`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn voice_endpoint_import(
        &self,
        json: &str,
    ) -> Result<Option<VoiceEndpointImport>, ApiError> {
        self.post_data("/api/voice/endpoints/import", &ImportBody { json })
            .await
    }

    /// Make endpoint `id` the speaking engine (`voiceEndpointActivate`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn voice_endpoint_activate(
        &self,
        id: &str,
    ) -> Result<Option<VoiceEndpointActivation>, ApiError> {
        self.post_data("/api/voice/endpoints/activate", &IdBody { id })
            .await
    }

    /// Forget endpoint `id` (`voiceEndpointRemove`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn voice_endpoint_remove(
        &self,
        id: &str,
    ) -> Result<Option<VoiceEndpointRemoval>, ApiError> {
        self.post_data("/api/voice/endpoints/remove", &IdBody { id })
            .await
    }

    /// The managed offline Whisper state (`whisperStatus`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn whisper_status(&self) -> Result<Option<WhisperStatusView>, ApiError> {
        self.get_data("/api/whisper/status").await
    }

    /// Install a Whisper tier, or the default when `tier` is `None` (`whisperInstall`). A refusal arrives as
    /// `ok: false` with `reason`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn whisper_install(
        &self,
        tier: Option<&str>,
    ) -> Result<Option<WhisperActionView>, ApiError> {
        self.post_data("/api/whisper/install", &TierBody { tier })
            .await
    }

    /// Start the Whisper server on `tier`, or the default when `None` (`whisperStart`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn whisper_start(
        &self,
        tier: Option<&str>,
    ) -> Result<Option<WhisperActionView>, ApiError> {
        self.post_data("/api/whisper/start", &TierBody { tier })
            .await
    }

    /// Stop the Whisper server (`whisperStop`). The `bridge.ts` type says `{ ok }`; the engine also sends `tier` and
    /// `reason`, which [`WhisperActionView`] keeps.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn whisper_stop(&self) -> Result<Option<WhisperActionView>, ApiError> {
        self.post_data("/api/whisper/stop", &EmptyBody {}).await
    }

    /// Delete a downloaded tier's weights (`whisperRemove`). The engine refuses the running tier.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn whisper_remove(&self, tier: &str) -> Result<Option<WhisperActionView>, ApiError> {
        self.post_data("/api/whisper/remove", &TierBody { tier: Some(tier) })
            .await
    }

    /// Read `text` aloud with `voice_id` and `provider` when given, else the settings (`speak`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn speak(
        &self,
        text: &str,
        voice_id: Option<&str>,
        provider: Option<&str>,
    ) -> Result<Option<Speech>, ApiError> {
        self.post_data(
            "/api/tts/speak",
            &SpeakBody {
                text,
                voice_id,
                provider,
            },
        )
        .await
    }

    /// The Meetings panel's view of the Hub (`meetings`). An unset `query` field is left out of the query string.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn meetings(&self, query: &MeetingsQuery) -> Result<Option<MeetingsView>, ApiError> {
        let limit = query.limit.map(|n| n.to_string());
        let offset = query.offset.map(|n| n.to_string());
        let mut pairs: Vec<(&str, &str)> = Vec::new();
        if let Some(l) = limit.as_deref() {
            pairs.push(("limit", l));
        }
        if let Some(o) = offset.as_deref() {
            pairs.push(("offset", o));
        }
        if let Some(q) = query.q.as_deref().filter(|q| !q.is_empty()) {
            pairs.push(("q", q));
        }
        get_query(self, "/api/meetings", &pairs).await
    }

    /// One meeting's decrypted notes, by file name (`meetingDetail`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn meeting_detail(&self, file: &str) -> Result<Option<MeetingDetailReply>, ApiError> {
        get_query(self, "/api/meetings/detail", &[("file", file)]).await
    }

    /// Mark action item `id` done or not done (`meetingTodoMark`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the wire field `done` is a plain bool"
    )]
    pub async fn meeting_todo_mark(
        &self,
        id: &str,
        done: bool,
    ) -> Result<Option<MeetingTodoReply>, ApiError> {
        self.post_data("/api/meetings/todo", &TodoBody { id, done })
            .await
    }

    /// Claim a pairing code for the Hub (`meetingsPair`). The token comes back once; the renderer stores it at the
    /// returned `vault_ref`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn meetings_pair(&self, code: &str) -> Result<Option<MeetingsPairReply>, ApiError> {
        self.post_data("/api/meetings/pair", &PairBody { code })
            .await
    }
}
