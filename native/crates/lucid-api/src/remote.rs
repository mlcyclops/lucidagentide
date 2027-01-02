// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `remote` route family of `bridge.ts`. See `PORTING.md` for the methods it covers.
//!
//! Three groups: the browser relay host and the agent-controlled browser window, collab sharing (host,
//! guest, relay, P2P policy), and remote spokes. Refusals the bridge folded into `{ ok: false }` surface as
//! [`ApiError::Refused`] here; a missing payload is `Ok(None)`, as the bridge's `getData` returns `null`.

use std::fmt::Write as _;

use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::{ApiError, Client};

/// Whether to ask the engine to load the unpacked extension into Chrome (`loadIntoChrome`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChromeLoad {
    /// Do not load it.
    Skip,
    /// Load it.
    Load,
}

impl ChromeLoad {
    fn wire(self) -> bool {
        matches!(self, Self::Load)
    }
}

/// Whether a collab share lets guests drive the host (`allowEdit`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum EditAccess {
    /// Guests see the session only.
    ViewOnly,
    /// Guests may send prompts and switch model or folder.
    Edit,
}

impl EditAccess {
    fn wire(self) -> bool {
        matches!(self, Self::Edit)
    }
}

/// Whether the embedded relay is started or stopped (`enabled`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RelayServe {
    /// Stop the relay.
    Stop,
    /// Start the relay.
    Start,
}

impl RelayServe {
    fn wire(self) -> bool {
        matches!(self, Self::Start)
    }
}

/// The `policy.mode` of the browser relay host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum RelayPolicyMode {
    /// Off.
    #[default]
    Off,
    /// The user installs the extension.
    User,
    /// LUCID installs it.
    Auto,
}

/// `BrowserRelayStatusView.state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum RelayState {
    /// The platform cannot host the relay.
    Unsupported,
    /// The native host is not registered with the browser.
    Unregistered,
    /// Registered, but the manifest or launcher needs repair.
    NeedsRepair,
    /// Ready.
    Ready,
}

/// The policy block of [`BrowserRelayStatusView`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RelayPolicy {
    /// The mode.
    pub mode: RelayPolicyMode,
    /// The extension directory the policy points at, when set.
    pub extension_dir: Option<String>,
    /// Whether the policy is managed by an org.
    pub managed: bool,
}

/// The extension facts of [`BrowserRelayStatusView`], flattened into the same JSON object.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RelayExtension {
    /// The extension directory.
    pub extension_dir: String,
    /// The extension id.
    pub extension_id: String,
    /// Whether the extension id is allowed.
    pub extension_id_allowed: bool,
    /// Whether the extension is installed.
    pub extension_installed: bool,
}

/// The omp Chrome browser relay host (`BrowserRelayStatusView`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct BrowserRelayStatusView {
    /// Whether the platform supports the relay.
    pub supported: bool,
    /// The platform name.
    pub platform: String,
    /// The native messaging host name.
    pub host_name: String,
    /// Whether the host is registered.
    pub registered: bool,
    /// The manifest path, when written.
    pub manifest_path: Option<String>,
    /// The argv the host launcher runs.
    pub launcher_target: Option<Vec<String>>,
    /// Whether the launcher is LUCID's gated one.
    pub launcher_gated: Option<bool>,
    /// Extension ids allowed to connect.
    pub allowed_extension_ids: Vec<String>,
    /// The extension facts.
    #[serde(flatten)]
    pub extension: RelayExtension,
    /// Live relay endpoints.
    pub endpoints: Vec<String>,
    /// The policy.
    pub policy: RelayPolicy,
    /// The state.
    pub state: RelayState,
    /// Human-readable problems.
    pub problems: Vec<String>,
}

/// The result of `browser-relay/install` (`BrowserRelayInstallView`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct BrowserRelayInstallView {
    /// Whether the install succeeded.
    pub ok: bool,
    /// How it was installed: `omp`, `host-only`, or none.
    pub how: Option<String>,
    /// The message to show.
    pub message: String,
    /// Extra detail.
    pub detail: Option<String>,
    /// The extension directory.
    pub extension_dir: String,
    /// The extension id.
    pub extension_id: String,
    /// The status after install.
    pub status: BrowserRelayStatusView,
}

/// The agent-controlled browser window's status (`BrowserStatusView`). Built by [`Client::browser_status`], which
/// re-defaults missing or mistyped fields as the bridge does.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct BrowserStatusView {
    /// Whether the window is open.
    pub active: bool,
    /// The page title.
    pub title: String,
    /// The page URL.
    pub url: String,
    /// When the window started, in ms since the epoch.
    pub started_at: Option<u64>,
    /// Screenshots taken so far.
    pub shots: u64,
}

/// A participant in a collab share. Only the fields the client reads are typed; the rest pass through
/// in `extra`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct CollabParticipant {
    /// Display name.
    #[serde(default)]
    pub name: String,
    /// Every other field the engine sent.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// A relay the collab share uses (`CollabRelay`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CollabRelay {
    /// WebSocket base.
    pub ws_base: String,
    /// HTTP base.
    pub http_base: String,
    /// Label.
    pub label: String,
    /// Where the relay came from.
    pub source: String,
    /// PWA base, when offered.
    pub pwa_base: Option<String>,
    /// Whether it is gated.
    pub gated: Option<bool>,
}

/// The share status (`CollabShareStatus`). Its links carry the room key, so `Debug` redacts them.
#[derive(Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CollabShareStatus {
    /// Whether a share is live.
    pub active: bool,
    /// Room id.
    pub room_id: Option<String>,
    /// Full (edit-capable) link.
    pub full_link: Option<String>,
    /// View-only link.
    pub view_link: Option<String>,
    /// Browser link.
    pub browser_link: Option<String>,
    /// Always-view-only browser link.
    pub browser_view_link: Option<String>,
    /// Relay label.
    pub relay_label: Option<String>,
    /// Relay source.
    pub relay_source: Option<String>,
    /// Start time.
    pub started_at: Option<u64>,
    /// Whether guests may drive the host.
    pub allow_edit: Option<bool>,
    /// Participant count.
    pub participant_count: u64,
    /// Participants.
    pub participants: Vec<CollabParticipant>,
    /// Relay in use.
    pub relay: Option<CollabRelay>,
    /// Why hosting policy withholds `relay`.
    pub relay_refused: Option<String>,
    /// Why the relay check ended the last share (until the next start).
    pub share_ended: Option<String>,
    /// Whether the share runs over direct WebRTC.
    pub direct: Option<bool>,
}

impl std::fmt::Debug for CollabShareStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CollabShareStatus")
            .field("active", &self.active)
            .field("room_id", &redacted(self.room_id.as_ref()))
            .field("full_link", &redacted(self.full_link.as_ref()))
            .field("view_link", &redacted(self.view_link.as_ref()))
            .field("browser_link", &redacted(self.browser_link.as_ref()))
            .field(
                "browser_view_link",
                &redacted(self.browser_view_link.as_ref()),
            )
            .field("relay_label", &self.relay_label)
            .field("allow_edit", &self.allow_edit)
            .field("participant_count", &self.participant_count)
            .field("relay", &self.relay)
            .finish_non_exhaustive()
    }
}

/// Whether a secret is there, never what it is.
fn redacted(value: Option<&String>) -> Option<&'static str> {
    value.map(|_| "<redacted>")
}

/// The "be the relay" status (`CollabRelayServeStatus`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CollabRelayServeStatus {
    /// Whether the embedded relay runs.
    pub running: bool,
    /// Hostname.
    pub hostname: Option<String>,
    /// Port.
    pub port: Option<u16>,
    /// WebSocket base.
    pub ws_base: Option<String>,
    /// Open rooms.
    pub rooms: Option<u64>,
    /// Bindable addresses, passed through.
    pub addresses: Option<Vec<Value>>,
    /// Managed policy.
    pub managed: RelayManaged,
}

/// The managed policy of [`CollabRelayServeStatus`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RelayManaged {
    /// Whether the toggle is locked.
    pub locked: bool,
    /// Whether the org allows serving a relay.
    pub allow_serve: bool,
    /// The org name.
    pub org: Option<String>,
}

/// The P2P preference and ICE servers (`CollabP2PConfig`). `Debug` redacts the TURN credential.
#[derive(Clone, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CollabP2PConfig {
    /// Prefer a direct connection.
    pub prefer_direct: bool,
    /// STUN/TURN URLs.
    pub ice_urls: Vec<String>,
    /// TURN username.
    pub turn_username: Option<String>,
    /// TURN credential.
    pub turn_credential: Option<String>,
}

impl std::fmt::Debug for CollabP2PConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CollabP2PConfig")
            .field("prefer_direct", &self.prefer_direct)
            .field("ice_urls", &self.ice_urls)
            .field("turn_username", &self.turn_username)
            .field("turn_credential", &redacted(self.turn_credential.as_ref()))
            .finish()
    }
}

/// `collabP2PConfig`'s reply.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CollabP2PReply {
    /// The config.
    pub config: CollabP2PConfig,
    /// The name a P2P watcher shows.
    pub guest_name: String,
    /// Org lock.
    pub managed: P2PManaged,
}

/// The lock block of [`CollabP2PReply`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct P2PManaged {
    /// Whether the org locks collab settings.
    pub locked: bool,
}

/// A session header a joining guest receives (`CollabSessionHeaderView`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CollabSessionHeader {
    /// Session id.
    pub session_id: String,
    /// Title.
    pub title: String,
    /// Model.
    pub model: String,
    /// Host name.
    pub host_name: String,
    /// Start time.
    pub started_at: u64,
}

/// A transcript line in the guest welcome frame.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct CollabTranscriptLine {
    /// Role.
    pub role: String,
    /// Text.
    pub text: String,
    /// The turn still runs: this is its text so far.
    #[serde(default)]
    pub live: bool,
}

/// The frames `/api/collab/join` streams (`CollabGuestFrame`).
///
/// Deliberate difference: the bridge forwards any object with a `kind`; unknown kinds, and known kinds that do
/// not decode, are dropped here.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
#[non_exhaustive]
pub enum CollabGuestFrame {
    /// The first frame: header, transcript, participants.
    Welcome {
        /// Header.
        header: CollabSessionHeader,
        /// Transcript so far.
        transcript: Vec<CollabTranscriptLine>,
        /// Participants.
        participants: Vec<CollabParticipant>,
        /// Whether this guest is read-only.
        #[serde(rename = "readOnly")]
        read_only: bool,
    },
    /// A chat event, passed through as the engine sent it.
    Event {
        /// The event.
        event: Value,
    },
    /// Participant and model state.
    State {
        /// Participants.
        participants: Vec<CollabParticipant>,
        /// Model.
        model: String,
        /// Context usage percent.
        #[serde(rename = "contextPct")]
        context_pct: Option<f64>,
    },
    /// A failure to show.
    Error {
        /// Message.
        message: String,
    },
    /// What happens to the link while the session goes on.
    Notice {
        /// Message.
        message: String,
        /// The link is lost and being dialed again.
        redialing: bool,
    },
    /// The share ended.
    End {
        /// Reason.
        reason: String,
    },
}

/// The host inbox (`/api/collab/guest-inbox`), consumed on read.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct CollabGuestInbox {
    /// A pending guest prompt.
    pub prompt: Option<GuestPrompt>,
    /// Whether the guest asked to abort.
    pub abort: bool,
    /// A guest model pick.
    pub model: Option<GuestPick>,
    /// A guest folder pick.
    pub workspace: Option<GuestWorkspacePick>,
}

/// A guest prompt in the inbox.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct GuestPrompt {
    /// Text.
    pub text: String,
    /// Sender.
    pub from: String,
    /// Images, when attached.
    pub images: Option<Vec<String>>,
}

/// A guest model pick.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct GuestPick {
    /// Model value.
    pub value: String,
    /// Sender.
    pub from: String,
}

/// A guest folder pick.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct GuestWorkspacePick {
    /// Host-local path.
    pub path: String,
    /// Sender.
    pub from: String,
}

/// The `{ ok, error }` shape the guest writes answer with.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct GuestWriteReply {
    /// Whether the host accepted it.
    pub sent: Option<bool>,
}

/// Remote-spoke views (`RecallView`, `RemoteHubView`, `RemoteStatusView`, `RemoteApprovalsView`,
/// `RemoteActionView`) are returned as the engine sent them. Their TS shapes live in
/// `desktop/renderer/remote_spokes_model.ts` and are not typed here yet (see the report).
pub type RemoteView = Value;

impl Client {
    /// `browserStatus`: the browser window's status, or `None` when the engine sent no `active` field.
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn browser_status(&self) -> Result<Option<BrowserStatusView>, ApiError> {
        let data: Option<Value> = self.get_data("/api/browser/status").await?;
        Ok(data.and_then(|v| {
            let active = v.get("active")?.as_bool() == Some(true);
            let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
            Some(BrowserStatusView {
                active,
                title: text("title"),
                url: text("url"),
                started_at: v.get("startedAt").and_then(Value::as_u64),
                shots: v.get("shots").and_then(Value::as_u64).unwrap_or(0),
            })
        }))
    }

    /// `browserShot`: the latest screenshot as a data URL, or `None` when there is none yet.
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn browser_shot(&self) -> Result<Option<String>, ApiError> {
        #[derive(Deserialize)]
        struct Shot {
            png: String,
        }
        Ok(self
            .get_data::<Shot>("/api/browser/shot")
            .await?
            .map(|s| s.png))
    }

    /// `browserClose` and `browserStop`: close the browser window. The engine answers `{ closed: true }`.
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn browser_close(&self) -> Result<(), ApiError> {
        self.post_data::<Value>("/api/browser/close", &json!({}))
            .await
            .map(|_| ())
    }

    /// `browserStop`: same route as [`Client::browser_close`]; the turn-stop half is renderer-side.
    ///
    /// # Errors
    /// As [`Client::browser_close`].
    pub async fn browser_stop(&self) -> Result<(), ApiError> {
        self.browser_close().await
    }

    /// `browserRelayStatus`.
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn browser_relay_status(&self) -> Result<Option<BrowserRelayStatusView>, ApiError> {
        self.get_data("/api/browser-relay/status").await
    }

    /// `browserRelayInstall`. `load_into_chrome` is sent as a strict boolean.
    ///
    /// # Errors
    /// [`ApiError::Refused`] when the engine says why the install failed.
    pub async fn browser_relay_install(
        &self,
        load_into_chrome: ChromeLoad,
    ) -> Result<BrowserRelayInstallView, ApiError> {
        self.post_reply(
            "/api/browser-relay/install",
            &json!({ "loadIntoChrome": load_into_chrome.wire() }),
        )
        .await
    }

    /// `collabStatus`.
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn collab_status(&self) -> Result<Option<CollabShareStatus>, ApiError> {
        self.get_data("/api/collab/status").await
    }

    /// `collabStart`. A refusal (for example no relay) is [`ApiError::Refused`].
    ///
    /// # Errors
    /// [`ApiError::Refused`] or transport/decode failures.
    pub async fn collab_start(
        &self,
        allow_edit: EditAccess,
        fav_models: &[String],
    ) -> Result<CollabShareStatus, ApiError> {
        self.post_reply(
            "/api/collab/start",
            &json!({ "allowEdit": allow_edit.wire(), "favModels": fav_models }),
        )
        .await
    }

    /// `collabStop`.
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn collab_stop(&self) -> Result<Option<CollabShareStatus>, ApiError> {
        self.post_data("/api/collab/stop", &json!({})).await
    }

    /// `collabPushToken`: `None` clears the cached token. The reply is whether a token is present.
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn collab_push_token(
        &self,
        id_token: Option<&str>,
        expires_at: Option<f64>,
    ) -> Result<Option<bool>, ApiError> {
        #[derive(Deserialize)]
        struct Present {
            present: bool,
        }
        Ok(self
            .post_data::<Present>(
                "/api/collab/token",
                &json!({ "idToken": id_token, "expiresAt": expires_at }),
            )
            .await?
            .map(|p| p.present))
    }

    /// `collabBroadcastPreview`: `sent` is false when no relay share is live or the image is not a data URL.
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn collab_broadcast_preview(
        &self,
        image: &str,
        label: Option<&str>,
    ) -> Result<Option<bool>, ApiError> {
        let body = match label {
            Some(l) => json!({ "image": image, "label": l }),
            None => json!({ "image": image }),
        };
        Ok(self
            .post_data::<GuestWriteReply>("/api/collab/preview", &body)
            .await?
            .and_then(|r| r.sent))
    }

    /// `collabGuestInbox` (host side, consume-on-read).
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn collab_guest_inbox(&self) -> Result<Option<CollabGuestInbox>, ApiError> {
        self.get_data("/api/collab/guest-inbox").await
    }

    /// `collabGuestSendPrompt` (guest side). An empty `images` slice is not sent.
    ///
    /// # Errors
    /// [`ApiError::Refused`] when read-only or not connected.
    pub async fn collab_guest_send_prompt(
        &self,
        text: &str,
        images: &[String],
    ) -> Result<GuestWriteReply, ApiError> {
        let body = if images.is_empty() {
            json!({ "text": text })
        } else {
            json!({ "text": text, "images": images })
        };
        self.post_reply("/api/collab/guest-prompt", &body).await
    }

    /// `collabGuestAbort`.
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn collab_guest_abort(&self) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/collab/guest-abort", &json!({})).await
    }

    /// `collabGuestSetModel`.
    ///
    /// # Errors
    /// [`ApiError::Refused`] when the switch is not allowed here.
    pub async fn collab_guest_set_model(&self, value: &str) -> Result<GuestWriteReply, ApiError> {
        self.post_reply("/api/collab/guest-model", &json!({ "value": value }))
            .await
    }

    /// `collabGuestSetWorkspace`.
    ///
    /// # Errors
    /// [`ApiError::Refused`] when the switch is not allowed here.
    pub async fn collab_guest_set_workspace(&self, id: &str) -> Result<GuestWriteReply, ApiError> {
        self.post_reply("/api/collab/guest-workspace", &json!({ "id": id }))
            .await
    }

    /// `collabSetRelay`.
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn collab_set_relay(
        &self,
        url: Option<&str>,
        public_opt_in: Option<bool>,
    ) -> Result<Option<Option<CollabRelay>>, ApiError> {
        #[derive(Deserialize)]
        struct Relay {
            relay: Option<CollabRelay>,
        }
        let mut body = json!({});
        if let Some(u) = url {
            body["url"] = json!(u);
        }
        if let Some(p) = public_opt_in {
            body["publicOptIn"] = json!(p);
        }
        Ok(self
            .post_data::<Relay>("/api/collab/relay", &body)
            .await?
            .map(|r| r.relay))
    }

    /// `collabRelayServeStatus`.
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn collab_relay_serve_status(
        &self,
    ) -> Result<Option<CollabRelayServeStatus>, ApiError> {
        self.get_data("/api/collab/relay/status").await
    }

    /// `collabRelayServe`: `enabled: false` stops the relay and returns its status.
    ///
    /// # Errors
    /// [`ApiError::Refused`] when governance refuses the bind.
    pub async fn collab_relay_serve(
        &self,
        enabled: RelayServe,
        host: Option<&str>,
        port: Option<u16>,
    ) -> Result<CollabRelayServeStatus, ApiError> {
        let mut body = json!({ "enabled": enabled.wire() });
        if let Some(h) = host {
            body["host"] = json!(h);
        }
        if let Some(p) = port {
            body["port"] = json!(p);
        }
        self.post_reply("/api/collab/relay/serve", &body).await
    }

    /// `collabLeave`.
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn collab_leave(&self) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/collab/leave", &json!({})).await
    }

    /// `collabP2PConfig`.
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn collab_p2p_config(&self) -> Result<Option<CollabP2PReply>, ApiError> {
        self.get_data("/api/collab/p2p").await
    }

    /// `collabSetP2P`. Only the given fields are sent.
    ///
    /// # Errors
    /// [`ApiError::Refused`] when the org locks collab settings.
    pub async fn collab_set_p2p(&self, patch: &Value) -> Result<CollabP2PConfigReply, ApiError> {
        self.post_reply("/api/collab/p2p", patch).await
    }

    /// `collabAuthorizeConnect`: `Ok(())` when the endpoint is allowed; a policy refusal is
    /// [`ApiError::Refused`] with the engine's reason.
    ///
    /// # Errors
    /// [`ApiError::Refused`] with the policy reason, or transport failures.
    pub async fn collab_authorize_connect(&self, endpoint: &str) -> Result<(), ApiError> {
        // A top-level `{ ok, error }` with no `data`, so `read_reply` does not fit.
        #[derive(Deserialize)]
        struct Authz {
            ok: Option<bool>,
            error: Option<String>,
        }
        let res = self
            .post(
                "/api/collab/authorize-connect",
                &json!({ "endpoint": endpoint }),
            )?
            .send()
            .await
            .map_err(ApiError::from_reqwest)?;
        let status = res.status().as_u16();
        let bytes = res.bytes().await.map_err(ApiError::from_reqwest)?;
        let r: Authz = lucid_base::json::from_slice(&bytes).map_err(ApiError::from)?;
        if r.ok == Some(true) {
            Ok(())
        } else {
            Err(ApiError::Refused(
                r.error.unwrap_or_else(|| format!("backend error {status}")),
            ))
        }
    }

    /// `collabAudit`: fire-and-forget as in the bridge; the reply is ignored, so a refused audit is not an error.
    ///
    /// # Errors
    /// Transport failures.
    pub async fn collab_audit(&self, action: &str, meta: &Value) -> Result<(), ApiError> {
        self.post(
            "/api/collab/audit",
            &json!({ "action": action, "meta": meta }),
        )?
        .send()
        .await
        .map_err(ApiError::from_reqwest)?;
        Ok(())
    }

    /// `collabJoin`: stream guest frames to `on_frame` until the share ends or `stop` fires.
    ///
    /// The engine answers either a JSON error envelope (malformed link, policy refusal) before any frame,
    /// or NDJSON frames. Ping lines and lines without a `kind` are skipped; an unknown `kind` is skipped.
    ///
    /// The caller owns `stop`: [`Client::collab_leave`] does not cancel a running join, and a new join does not
    /// cancel the previous one (the bridge does both).
    ///
    /// # Errors
    /// [`ApiError::Refused`] for the envelope, transport failures, or a non-success status.
    pub async fn collab_join(
        &self,
        link: &str,
        mut on_frame: impl FnMut(CollabGuestFrame) + Send,
        stop: &CancellationToken,
    ) -> Result<(), ApiError> {
        let req = self.post("/api/collab/join", &json!({ "link": link }))?;
        let mut res = tokio::select! {
            () = stop.cancelled() => return Ok(()),
            r = req.send() => r.map_err(ApiError::from_reqwest)?,
        };
        let json_body = res
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|c| c.contains("application/json"));
        if !res.status().is_success() || json_body {
            return Err(Client::read_reply::<Value>(res)
                .await
                .err()
                .unwrap_or(ApiError::Refused(
                    "The engine did not answer. Try again in a moment.".to_owned(),
                )));
        }
        let mut buf: Vec<u8> = Vec::new();
        loop {
            let chunk = tokio::select! {
                () = stop.cancelled() => return Ok(()),
                c = res.chunk() => c.map_err(ApiError::from_reqwest)?,
            };
            let Some(chunk) = chunk else { break };
            buf.extend_from_slice(&chunk);
            while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
                let frame_line: Vec<u8> = buf.drain(..=pos).collect();
                if let Some(frame) = parse_frame(&frame_line) {
                    on_frame(frame);
                }
            }
        }
        if let Some(frame) = parse_frame(&buf) {
            on_frame(frame);
        }
        Ok(())
    }

    /// `remoteSpokes`: the hub's spokes, scopes and actions, as the engine sent them.
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn remote_spokes(&self) -> Result<Option<RemoteView>, ApiError> {
        self.get_data("/api/remote-spokes").await
    }

    /// `remoteSpokeRecall`. `since` is sent only when given; `task` only when non-empty.
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn remote_spoke_recall(
        &self,
        node: &str,
        task: Option<&str>,
        since: Option<u64>,
    ) -> Result<Option<RemoteView>, ApiError> {
        let mut body = json!({ "node": node });
        if let Some(t) = task.filter(|t| !t.is_empty()) {
            body["task"] = json!(t);
        }
        if let Some(s) = since {
            body["since"] = json!(s);
        }
        self.post_data("/api/remote-spokes/recall", &body).await
    }

    /// `remoteSpokeStatus`. The node is URI-encoded into the query.
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn remote_spoke_status(&self, node: &str) -> Result<Option<RemoteView>, ApiError> {
        self.get_data(&format!("/api/remote-spokes/status?node={}", encode(node)))
            .await
    }

    /// `remoteSpokeApprovals`. The node is URI-encoded into the query.
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn remote_spoke_approvals(&self, node: &str) -> Result<Option<RemoteView>, ApiError> {
        self.get_data(&format!(
            "/api/remote-spokes/approvals?node={}",
            encode(node)
        ))
        .await
    }

    /// `remoteSpokeDecide`. `input` is sent as given.
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn remote_spoke_decide(&self, input: &Value) -> Result<Option<RemoteView>, ApiError> {
        self.post_data("/api/remote-spokes/decide", input).await
    }

    /// `remoteSpokeAct`: POST `/api/remote-spokes/<op>` with `input`.
    ///
    /// # Errors
    /// Transport, status or decode failures.
    pub async fn remote_spoke_act(
        &self,
        op: &str,
        input: &Value,
    ) -> Result<Option<RemoteView>, ApiError> {
        self.post_data(&format!("/api/remote-spokes/{op}"), input)
            .await
    }
}

/// The `{ ok, error }` shape of `collabSetP2P` is the config reply on success.
pub type CollabP2PConfigReply = Value;

fn parse_frame(line: &[u8]) -> Option<CollabGuestFrame> {
    let v: Value = lucid_base::json::from_slice(line.trim_ascii()).ok()?;
    if v.get("type").and_then(Value::as_str) == Some("ping") {
        return None;
    }
    serde_json::from_value(v).ok()
}

/// Percent-encode a query value the way `encodeURIComponent` does for the unreserved set.
fn encode(s: &str) -> String {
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

#[cfg(test)]
mod secret_tests {
    use super::{CollabP2PConfig, CollabShareStatus};

    #[test]
    fn debug_never_prints_a_link_or_a_turn_credential() {
        let status: CollabShareStatus = serde_json::from_value(serde_json::json!({
            "active": true, "roomId": "ROOMSECRET", "fullLink": "wss://r/SECRET1",
            "viewLink": "wss://r/SECRET2", "browserLink": "https://r/#SECRET3",
            "browserViewLink": "https://r/#SECRET4", "participantCount": 0, "participants": []
        }))
        .expect("status");
        let ice: CollabP2PConfig = serde_json::from_value(serde_json::json!({
            "preferDirect": true, "iceUrls": [], "turnCredential": "SECRET5"
        }))
        .expect("p2p");
        let shown = format!("{status:?} {ice:?}");
        assert!(!shown.contains("SECRET"), "{shown}");
    }
}
