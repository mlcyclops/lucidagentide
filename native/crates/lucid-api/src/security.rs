// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `security` route family of `bridge.ts`: the security snapshot and its review acks, the sandbox and MXC
//! controls, engineering briefs and reports, the China and third-party acknowledgements, managed policy, the
//! secret-intake dialog routes and the vault destination.
//!
//! Every method maps one `bridge.ts` export. The old `getData`/`post` helpers returned `null` on any failure; these
//! return `Result<Option<T>, ApiError>` and `.ok().flatten()` reproduces the old behavior (PORTING.md).

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{ApiError, Client};

/// Percent-encode a query value: every byte outside RFC 3986 unreserved is escaped (`encodeURIComponent`).
fn enc(s: &str) -> String {
    use std::fmt::Write;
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

/// A block the security gate raised, as the live list and the GUI show it (`BlockRecord`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct BlockRecord {
    /// Stable block id.
    pub id: String,
    /// The tool that tripped the gate.
    pub tool: String,
    /// Severity label.
    pub severity: String,
    /// The findings text.
    pub findings: String,
    /// Why the gate blocked.
    pub reason: String,
    /// When it was raised.
    pub at: String,
    /// Where the block sits now.
    pub status: BlockStatus,
    /// Who reviewed it, when reviewed.
    pub reviewer: Option<String>,
}

/// A block's review state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum BlockStatus {
    /// Waiting for a review.
    Quarantined,
    /// A reviewer released it.
    Approved,
    /// A reviewer dismissed it.
    Dismissed,
    /// A status this client does not know.
    #[serde(other)]
    Unknown,
}

/// One isolation-state reading of the runtime sandbox (`SandboxStateView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SandboxState {
    /// The backend in use; `None` when no backend resolved.
    pub backend: Option<String>,
    /// MXC's isolation tier when the backend is `mxc`.
    pub tier: Option<String>,
    /// The sandbox isolates exec.
    pub isolated: bool,
    /// The user has been told.
    pub disclosed: bool,
    /// Host platform.
    pub platform: String,
    /// Why exec is blocked, when it is.
    pub exec_blocked: Option<String>,
    /// Exec goes through a proxy.
    pub proxied: bool,
    /// When this reading was taken.
    pub at: String,
    /// Why Windows exec fell back to passthrough, headline first.
    #[serde(default)]
    pub fallback: Vec<SandboxFallback>,
}

/// One reason an isolation backend fell back (`fallback` of [`SandboxState`]).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct SandboxFallback {
    /// Machine-readable kind.
    pub kind: String,
    /// The detail line.
    pub detail: String,
}

/// A folder grant (`SandboxGrantView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SandboxGrant {
    /// The granted folder.
    pub path: String,
    /// Read-only or read-write.
    pub mode: GrantMode,
    /// When it was granted.
    pub granted_at: String,
    /// Why it was granted.
    pub reason: String,
    /// Listed from an old file, revocable but never launched (ADR-0827).
    #[serde(default)]
    pub unconfirmed: bool,
}

/// Access level of a folder grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum GrantMode {
    /// Read and execute.
    Rx,
    /// Read and write.
    Rw,
    /// A mode this client does not know. Sending it fails with [`ApiError::Decode`] before any request.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// The sandbox switch and the MXC executor (`SandboxControlView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the engine's SandboxControlView wire shape field for field"
)]
pub struct SandboxControl {
    /// The sandbox is available on this host.
    pub available: bool,
    /// The user switched it off.
    pub user_off: bool,
    /// Policy locks the switch.
    pub policy_locked: bool,
    /// The sandbox is registered with omp.
    pub registered: bool,
    /// Folder grants are locked.
    #[serde(default)]
    pub folders_locked: bool,
    /// MXC executor state.
    pub mxc: Option<MxcStatus>,
}

/// The MXC executor on this host (`mxc` of [`SandboxControl`]).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct MxcStatus {
    /// The executor is staged.
    pub staged: bool,
    /// Isolation tier.
    pub tier: Option<String>,
    /// Elevated steps still needed.
    #[serde(default)]
    pub prep_needed: Vec<String>,
    /// A loopback exemption is still needed.
    pub loopback_needed: bool,
    /// Where the executor came from.
    pub source: Option<String>,
    /// Why it is not ready.
    pub reason: Option<String>,
    /// A boot task is installed.
    pub boot_task: Option<bool>,
}

/// A folder LUCID grants the contained agent (`RuntimeFolderView`), listed read-only.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct RuntimeFolder {
    /// The folder.
    pub path: String,
    /// Read-only or read-write.
    pub mode: GrantMode,
    /// Why LUCID grants it.
    pub why: String,
}

/// The sandbox status inside the security snapshot (`SandboxStatusView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SandboxStatus {
    /// Current isolation state.
    pub state: Option<SandboxState>,
    /// Refused subprocess reach-outs.
    #[serde(default)]
    pub egress_blocks: Vec<Value>,
    /// Standing folder grants.
    #[serde(default)]
    pub grants: Vec<SandboxGrant>,
    /// The switch and MXC state.
    pub control: Option<SandboxControl>,
    /// Folders LUCID grants.
    #[serde(default)]
    pub runtime_folders: Vec<RuntimeFolder>,
}

/// The `live` block of the snapshot: gate blocks the GUI owns.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct LiveBlocks {
    /// Waiting for review.
    pub quarantined: Vec<BlockRecord>,
    /// Released by a reviewer.
    pub approved: Vec<BlockRecord>,
    /// Dismissed by a reviewer.
    pub dismissed: Vec<BlockRecord>,
    /// Count of all of the above.
    pub total: u64,
}

/// Review acks: which rows a human already reviewed, and the findings watermark (`acks` of the snapshot).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SecurityAcks {
    /// Reviewed artifacts, keyed by artifact id.
    #[serde(default)]
    pub artifacts: std::collections::BTreeMap<String, ArtifactAck>,
    /// The findings-seen watermark.
    pub findings_seen: Option<u64>,
}

/// One reviewed artifact (`acks.artifacts` entry).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct ArtifactAck {
    /// When it was reviewed.
    pub at: String,
    /// Who reviewed it.
    pub reviewer: Option<String>,
}

/// The security snapshot (`GET /api/security`, `SecuritySnapshot`). The `DuckDB` audit lists stay as JSON: their row
/// shapes belong to the audit views, not to this family.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SecuritySnapshot {
    /// Scanner findings.
    #[serde(default)]
    pub findings: Vec<Value>,
    /// Unicode scan results.
    #[serde(default)]
    pub unicode: Vec<Value>,
    /// Approval rows.
    #[serde(default)]
    pub approvals: Vec<Value>,
    /// Quarantine rows.
    #[serde(default)]
    pub quarantine: Vec<Value>,
    /// Promotion-gate rows.
    #[serde(default)]
    pub promotion: Vec<Value>,
    /// Export rows.
    #[serde(default)]
    pub exports: Vec<Value>,
    /// Run rows.
    #[serde(default)]
    pub runs: Vec<Value>,
    /// Review acks.
    pub acks: Option<SecurityAcks>,
    /// Live gate blocks.
    pub live: Option<LiveBlocks>,
    /// Runtime sandbox posture.
    pub sandbox: Option<SandboxStatus>,
}

/// Result of `securityAck`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AckOutcome {
    /// Rows acked by this call.
    pub acked: u64,
    /// The findings watermark after the call.
    pub findings_seen: Option<u64>,
}

/// `securityAck` input: ack these artifact ids, or the findings watermark.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SecurityAckInput {
    /// Artifact ids to ack.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ids: Option<Vec<String>>,
    /// Advance the findings-seen watermark.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub findings: Option<bool>,
}

/// `sandboxMode` mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum SandboxMode {
    /// Turn the sandbox off.
    Off,
    /// Let the engine choose.
    Auto,
    /// Unregister the sandbox from omp.
    Unregister,
}

/// Result of `sandboxMode`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SandboxModeOutcome {
    /// The mode changed.
    pub changed: bool,
    /// One sentence for the GUI.
    pub detail: String,
    /// The control state after the change.
    pub control: Option<SandboxControl>,
}

/// Result of `mxcPrepare`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct MxcPrepareOutcome {
    /// The host changed.
    pub changed: bool,
    /// One sentence for the GUI.
    pub detail: String,
}

/// Result of `sandboxGrantAdd`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct GrantAddOutcome {
    /// A grant was added.
    pub added: bool,
    /// The user cancelled the folder picker.
    #[serde(default)]
    pub cancelled: bool,
    /// The granted folder.
    pub path: Option<String>,
    /// One sentence for the GUI.
    pub detail: String,
}

/// Result of `sandboxGrantRevoke`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct GrantRevokeOutcome {
    /// The grant was removed.
    pub revoked: bool,
    /// One sentence for the GUI.
    pub detail: String,
}

/// An engineering brief (`engineeringBrief`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct EngineeringBrief {
    /// The brief as Markdown.
    pub brief: String,
    /// The text the audio step reads.
    pub script_text: String,
    /// Counts per source.
    pub counts: std::collections::BTreeMap<String, u64>,
    /// The role the brief was written for.
    pub role: String,
    /// Where it was saved, when saved.
    pub saved_rel: Option<String>,
}

/// The audio render of a brief (`engineeringBriefAudio`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct BriefAudio {
    /// A note for the GUI.
    pub note: String,
    /// Base64 audio, absent when no provider produced it.
    pub audio_b64: Option<String>,
    /// MIME type of `audio_b64`.
    pub mime: String,
}

/// The POA&M export of a brief (`engineeringBriefPoam`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PoamExport {
    /// The CSV text.
    pub csv: String,
    /// Rows written.
    pub rows: u64,
    /// Suggested filename.
    pub filename: String,
}

/// The CKL export of a brief (`engineeringBriefCkl`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CklExport {
    /// The CKL XML text.
    pub ckl: String,
    /// Rows written.
    pub rows: u64,
    /// Suggested filename.
    pub filename: String,
}

/// A repo the report generator may read (`ReportRepo`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ReportRepo {
    /// Local path.
    pub path: String,
    /// Display name.
    pub name: String,
    /// The folder is a git checkout.
    pub is_git: bool,
    /// Remote URL, empty when none.
    pub remote_url: String,
    /// Remote host.
    pub host: String,
    /// The remote is on GitHub.
    pub is_git_hub: bool,
    /// Last activity, epoch milliseconds.
    pub last_active: u64,
}

/// A repo selection for a brief (`ReportRepoSelection`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ReportRepoSelection {
    /// Local path.
    pub path: String,
    /// Fetch before reading.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fetch: Option<bool>,
    /// Include pull requests.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prs: Option<bool>,
}

/// Result of `reportRepos`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ReportRepos {
    /// Known repos.
    pub repos: Vec<ReportRepo>,
    /// `gh` is authenticated.
    pub gh_auth: bool,
}

/// Result of `addReportRepo`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AddReportRepo {
    /// Known repos after the add.
    pub repos: Vec<ReportRepo>,
    /// `gh` is authenticated.
    pub gh_auth: bool,
    /// Why the add failed, when it did.
    pub error: Option<String>,
}

/// Whether a secret call may replace an existing entry (`confirmReplace`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Replace {
    /// Keep the existing entry; the call is refused when one is there.
    Keep,
    /// Replace the existing entry.
    Confirm,
}

impl Replace {
    fn confirmed(self) -> bool {
        matches!(self, Self::Confirm)
    }
}

/// Which report listing a call reads (`archived`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Archive {
    /// The live reports.
    Live,
    /// The archived reports.
    Archived,
}

impl Archive {
    fn archived(self) -> bool {
        matches!(self, Self::Archived)
    }
}

/// The answer to an acknowledgement (`acknowledge`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Acknowledge {
    /// Withdraw the acknowledgement.
    Withdraw,
    /// Accept the acknowledgement.
    Accept,
}

impl Acknowledge {
    fn accepted(self) -> bool {
        matches!(self, Self::Accept)
    }
}

/// Kind of a saved report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ReportKind {
    /// After-action review.
    Aar,
    /// Engineering brief.
    Brief,
    /// A kind this client does not know. Sending it fails with [`ApiError::Decode`] before any request.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// A saved report in the list (`ReportEntry`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ReportEntry {
    /// Report kind.
    pub kind: ReportKind,
    /// Stable id.
    pub id: String,
    /// Title.
    pub title: String,
    /// Outcome label.
    pub outcome: String,
    /// Role it was written for.
    pub role: String,
    /// Last update, epoch milliseconds.
    pub updated_at: f64,
    /// Path relative to the reports folder.
    pub rel: String,
}

/// Result of `reportArchive`, `reportRestore` and `reportDelete`. Only the field of the call is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ReportMove {
    /// Archived by this call.
    #[serde(default)]
    pub archived: bool,
    /// Restored by this call.
    #[serde(default)]
    pub restored: bool,
    /// Deleted by this call.
    #[serde(default)]
    pub deleted: bool,
}

/// Result of `reportToKg`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct ReportToKgOutcome {
    /// The report reached the knowledge graph.
    pub ok: bool,
    /// Why it did not.
    pub error: Option<String>,
}

/// The China acknowledgement (`chinaAck`, `setChinaAck`, `thirdPartyAck`, `setThirdPartyAck`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Acknowledgement {
    /// The user acknowledged.
    pub acknowledged: bool,
}

/// The managed policy (`managed`, `GET /api/managed`). Fields this client does not read are ignored.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ManagedPolicy {
    /// An organization manages the policy.
    pub managed: bool,
    /// The organization's name.
    pub org_name: String,
    /// The policy source that cannot be read; the strictest settings are then in force.
    pub damaged: Option<String>,
    /// Why it cannot be read, as a clause.
    pub reason: Option<String>,
    /// The `LUCID_MANAGED_CONFIG` file that is not used, because an administrator's policy exists.
    pub ignored_variable_path: Option<String>,
}

/// A secret the agent asked for and the dialog has not answered yet (`SecretRequestView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SecretRequest {
    /// Request id.
    pub id: String,
    /// Who asked, from the authenticated caller's label.
    pub requester: String,
    /// The name the agent gave the secret.
    pub name: String,
    /// Vault kind (`apikey`, `token`, `pem`, `json`, ...).
    pub kind: String,
    /// Why the agent needs it.
    pub purpose: String,
    /// The env var it will be available as.
    pub env_name: Option<String>,
    /// Workspace folder name when scoped.
    pub workspace: Option<String>,
    /// The vault ref it lands under.
    #[serde(rename = "ref")]
    pub ref_: String,
    /// An entry under that ref will be replaced.
    pub replaces: bool,
    /// Label of the entry that would be replaced.
    pub replaces_label: Option<String>,
    /// Created, epoch milliseconds.
    pub created_at: u64,
    /// Expires, epoch milliseconds.
    pub expires_at: u64,
}

/// The envelope of `GET /api/secret/pending`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct PendingSecrets {
    requests: Vec<Value>,
}

/// Stored metadata after a secret landed in the vault (`SecretStoredView`). Never the value.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SecretStored {
    /// Vault ref.
    #[serde(rename = "ref")]
    pub ref_: String,
    /// Vault kind.
    pub kind: String,
    /// The saved entry's label.
    pub label: String,
    /// Env var name, when the agent named one.
    pub env_name: Option<String>,
    /// Last four characters, absent for short secrets.
    pub last4: Option<String>,
}

/// What a secret-dialog call answered (`SecretCallResult`): stored metadata, or the refusal and its `code`
/// (`not-found`, `empty`, `refused`, `file`, `fallback`, `unreachable`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SecretCallResult {
    /// The secret was stored.
    Stored(SecretStored),
    /// The engine refused, or could not be reached.
    Refused {
        /// The user-facing line.
        error: String,
        /// The refusal code.
        code: String,
    },
}

/// The answer to "Do you keep another secrets manager or vault?" (`SecretManagerAnswer`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum SecretManagerAnswer {
    /// No, only LUCID.
    None,
    /// Another one LUCID has no connector for.
    Other,
    /// Azure Key Vault.
    AzureKv,
    /// AWS Secrets Manager.
    AwsSm,
    /// Google Secret Manager.
    GcpSm,
    /// `HashiCorp` Vault.
    HashicorpVault,
}

/// The manager prompt state (`GET /api/secret/manager`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SecretManagerInfo {
    /// The enterprise add-on is installed.
    pub enterprise: bool,
    /// One sentence for the dialog.
    pub note: String,
}

/// What recording a manager answer did (`SecretManagerOutcome`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SecretManagerOutcome {
    /// A Contract C destination entry was written.
    pub saved: bool,
    /// The preference was recorded locally.
    pub recorded: bool,
    /// The enterprise connector is installed.
    pub enterprise: bool,
    /// One sentence for the dialog.
    pub detail: String,
}

/// Result of `secretFallback`: the user-only text file that is now open.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct SecretFallbackFile {
    /// The file's path.
    pub path: String,
}

/// The vault route envelope (`vaultDest`): `{ ok, data?, error? }`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct VaultEnvelope<T> {
    /// The call succeeded.
    pub ok: bool,
    /// The data, when `ok`.
    pub data: Option<T>,
    /// The refusal text, when not `ok`.
    pub error: Option<String>,
}

/// Drop the keys whose value is null, so an absent option is omitted from the body, as `JSON.stringify` does.
fn body(v: Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(m.into_iter().filter(|(_, v)| !v.is_null()).collect()),
        other => other,
    }
}

/// An enum as its wire value. `json!` would panic on a `skip_serializing` variant (`Unknown`); this errors instead.
fn wire(v: impl Serialize) -> Result<Value, ApiError> {
    serde_json::to_value(v).map_err(ApiError::Decode)
}

/// `engineeringBrief` options.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BriefOptions<'a> {
    /// The role to write for.
    pub role: Option<&'a str>,
    /// Save the brief to the reports folder.
    pub save: bool,
    /// Repos to include (empty sends none).
    pub repos: &'a [ReportRepoSelection],
    /// Only activity from the last N days.
    pub since_days: Option<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BriefBody<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    save: Option<bool>,
    repos: &'a [ReportRepoSelection],
    #[serde(skip_serializing_if = "Option::is_none")]
    since_days: Option<u32>,
}

impl Client {
    /// The security snapshot (`security`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn security(&self) -> Result<Option<SecuritySnapshot>, ApiError> {
        self.get_data("/api/security").await
    }

    /// Approve a quarantined block (`securityApprove`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn security_approve(&self, id: &str) -> Result<Option<BlockRecord>, ApiError> {
        self.post_data("/api/security/approve", &json!({ "id": id }))
            .await
    }

    /// Dismiss a quarantined block (`securityDismiss`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn security_dismiss(&self, id: &str) -> Result<Option<BlockRecord>, ApiError> {
        self.post_data("/api/security/dismiss", &json!({ "id": id }))
            .await
    }

    /// Dismiss every quarantined block; the count dismissed (`securityDismissAll`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn security_dismiss_all(&self) -> Result<Option<u64>, ApiError> {
        #[derive(Deserialize)]
        struct Dismissed {
            dismissed: u64,
        }
        Ok(self
            .post_data::<Dismissed>("/api/security/dismiss-all", &json!({}))
            .await?
            .map(|d| d.dismissed))
    }

    /// Mark review acks (`securityAck`). Acks view state only; they release nothing.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn security_ack(
        &self,
        input: &SecurityAckInput,
    ) -> Result<Option<AckOutcome>, ApiError> {
        self.post_data("/api/security/ack", input).await
    }

    /// Switch the runtime sandbox (`sandboxMode`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn sandbox_mode(
        &self,
        mode: SandboxMode,
    ) -> Result<Option<SandboxModeOutcome>, ApiError> {
        self.post_data("/api/security/sandbox/mode", &json!({ "mode": mode }))
            .await
    }

    /// Ask for a standing folder grant (`sandboxGrantAdd`). The engine opens the folder picker.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn sandbox_grant_add(
        &self,
        mode: GrantMode,
    ) -> Result<Option<GrantAddOutcome>, ApiError> {
        let mode = wire(mode)?;
        self.post_data("/api/security/sandbox-grant/add", &json!({ "mode": mode }))
            .await
    }

    /// Revoke a standing folder grant (`sandboxGrantRevoke`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn sandbox_grant_revoke(
        &self,
        path: &str,
    ) -> Result<Option<GrantRevokeOutcome>, ApiError> {
        self.post_data(
            "/api/security/sandbox-grant/revoke",
            &json!({ "path": path }),
        )
        .await
    }

    /// Run the elevated MXC preparation steps (`mxcPrepare`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn mxc_prepare(&self) -> Result<Option<MxcPrepareOutcome>, ApiError> {
        self.post_data("/api/security/mxc/prepare", &json!({}))
            .await
    }

    /// Write an engineering brief (`engineeringBrief`). Options that need a body go to `POST /api/brief`; the rest
    /// use the query string of `GET /api/brief`, as the bridge does.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn engineering_brief(
        &self,
        opts: &BriefOptions<'_>,
    ) -> Result<Option<EngineeringBrief>, ApiError> {
        if !opts.repos.is_empty() || opts.since_days.is_some() {
            return self
                .post_data(
                    "/api/brief",
                    &BriefBody {
                        role: opts.role,
                        save: opts.save.then_some(true),
                        repos: opts.repos,
                        since_days: opts.since_days,
                    },
                )
                .await;
        }
        let mut query = Vec::new();
        if let Some(role) = opts.role {
            query.push(format!("role={}", enc(role)));
        }
        if opts.save {
            query.push("save=1".to_owned());
        }
        let path = if query.is_empty() {
            "/api/brief".to_owned()
        } else {
            format!("/api/brief?{}", query.join("&"))
        };
        self.get_data(&path).await
    }

    /// Render a brief to audio (`engineeringBriefAudio`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn engineering_brief_audio(
        &self,
        provider: &str,
        voice_id: Option<&str>,
    ) -> Result<Option<BriefAudio>, ApiError> {
        self.post_data(
            "/api/brief/audio",
            &body(json!({ "provider": provider, "voiceId": voice_id })),
        )
        .await
    }

    /// The POA&M export of the current brief (`engineeringBriefPoam`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn engineering_brief_poam(&self) -> Result<Option<PoamExport>, ApiError> {
        self.get_data("/api/brief/poam").await
    }

    /// The CKL export of the current brief (`engineeringBriefCkl`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn engineering_brief_ckl(&self) -> Result<Option<CklExport>, ApiError> {
        self.get_data("/api/brief/ckl").await
    }

    /// The repos the report generator knows (`reportRepos`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn report_repos(&self) -> Result<Option<ReportRepos>, ApiError> {
        self.get_data("/api/report/repos").await
    }

    /// Add a repo by local path or URL (`addReportRepo`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn add_report_repo(
        &self,
        path: Option<&str>,
        url: Option<&str>,
    ) -> Result<Option<AddReportRepo>, ApiError> {
        self.post_data(
            "/api/report/repos/add",
            &body(json!({ "path": path, "url": url })),
        )
        .await
    }

    /// Saved reports, active or archived (`reports`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn reports(&self, archive: Archive) -> Result<Option<Vec<ReportEntry>>, ApiError> {
        let path = if archive.archived() {
            "/api/reports?archived=1"
        } else {
            "/api/reports"
        };
        self.get_data(path).await
    }

    /// One saved report (`report`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn report(
        &self,
        kind: ReportKind,
        rel: &str,
        archive: Archive,
    ) -> Result<Option<Value>, ApiError> {
        let kind = match kind {
            ReportKind::Aar => "aar",
            ReportKind::Brief => "brief",
            ReportKind::Unknown => return Err(ApiError::unknown_value()),
        };
        let archived = if archive.archived() {
            "&archived=1"
        } else {
            ""
        };
        self.get_data(&format!(
            "/api/report?kind={}&rel={}{archived}",
            enc(kind),
            enc(rel)
        ))
        .await
    }

    /// Archive a saved report (`reportArchive`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn report_archive(
        &self,
        kind: ReportKind,
        rel: &str,
    ) -> Result<Option<ReportMove>, ApiError> {
        self.report_move("archive", kind, rel).await
    }

    /// Restore an archived report (`reportRestore`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn report_restore(
        &self,
        kind: ReportKind,
        rel: &str,
    ) -> Result<Option<ReportMove>, ApiError> {
        self.report_move("restore", kind, rel).await
    }

    /// Delete a saved report (`reportDelete`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn report_delete(
        &self,
        kind: ReportKind,
        rel: &str,
    ) -> Result<Option<ReportMove>, ApiError> {
        self.report_move("delete", kind, rel).await
    }

    async fn report_move(
        &self,
        verb: &str,
        kind: ReportKind,
        rel: &str,
    ) -> Result<Option<ReportMove>, ApiError> {
        let kind = wire(kind)?;
        self.post_data(
            &format!("/api/report/{verb}"),
            &json!({ "kind": kind, "rel": rel }),
        )
        .await
    }

    /// Send a report to the knowledge graph at `scope` (`reportToKg`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn report_to_kg(
        &self,
        kind: ReportKind,
        rel: &str,
        scope: &str,
        archived: Option<bool>,
    ) -> Result<Option<ReportToKgOutcome>, ApiError> {
        let kind = wire(kind)?;
        self.post_data(
            "/api/report/to-kg",
            &body(json!({ "kind": kind, "rel": rel, "scope": scope, "archived": archived })),
        )
        .await
    }

    /// The China acknowledgement (`chinaAck`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn china_ack(&self) -> Result<Option<Acknowledgement>, ApiError> {
        self.get_data("/api/china-ack").await
    }

    /// Record the China acknowledgement (`setChinaAck`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn set_china_ack(
        &self,
        acknowledge: Acknowledge,
    ) -> Result<Option<Acknowledgement>, ApiError> {
        self.post_data(
            "/api/china-ack",
            &json!({ "acknowledge": acknowledge.accepted() }),
        )
        .await
    }

    /// The third-party acknowledgement (`thirdPartyAck`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn third_party_ack(&self) -> Result<Option<Acknowledgement>, ApiError> {
        self.get_data("/api/thirdparty-ack").await
    }

    /// Record the third-party acknowledgement (`setThirdPartyAck`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn set_third_party_ack(
        &self,
        acknowledge: Acknowledge,
    ) -> Result<Option<Acknowledgement>, ApiError> {
        self.post_data(
            "/api/thirdparty-ack",
            &json!({ "acknowledge": acknowledge.accepted() }),
        )
        .await
    }

    /// The managed policy (`managed`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn managed(&self) -> Result<Option<ManagedPolicy>, ApiError> {
        self.get_data("/api/managed").await
    }

    /// Secret requests waiting for an answer (`secretPending`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn secret_pending(&self) -> Result<Vec<SecretRequest>, ApiError> {
        Ok(self
            .get_data::<PendingSecrets>("/api/secret/pending")
            .await?
            .map(|p| {
                p.requests
                    .into_iter()
                    .filter_map(|r| serde_json::from_value(r).ok())
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Store a typed secret for a pending request (`secretSubmit`). The value never comes back.
    pub async fn secret_submit(
        &self,
        id: &str,
        value: &str,
        confirm_replace: Replace,
    ) -> SecretCallResult {
        self.secret_store(
            "/api/secret/submit",
            &json!({ "id": id, "value": value, "confirmReplace": confirm_replace.confirmed() }),
        )
        .await
    }

    /// Store a secret read from a file for a pending request (`secretSubmitFile`).
    pub async fn secret_submit_file(
        &self,
        id: &str,
        path: &str,
        confirm_replace: Replace,
    ) -> SecretCallResult {
        self.secret_store(
            "/api/secret/submit-file",
            &json!({ "id": id, "path": path, "confirmReplace": confirm_replace.confirmed() }),
        )
        .await
    }

    /// Cancel a pending request; `true` when the engine accepted the cancel (`secretCancel`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn secret_cancel(&self, id: &str) -> Result<bool, ApiError> {
        Ok(self
            .post_data::<Value>("/api/secret/cancel", &json!({ "id": id }))
            .await?
            .is_some_and(|d| d["cancelled"] == true))
    }

    /// Open the user-only fallback text file for a request (`secretFallback`).
    ///
    /// # Errors
    ///
    /// [`ApiError::Refused`] with the engine's words (whatever the status) when no path came back;
    /// [`ApiError::Transport`] or [`ApiError::Decode`] when there is no JSON answer.
    pub async fn secret_fallback(
        &self,
        id: &str,
        confirm_replace: Replace,
    ) -> Result<SecretFallbackFile, ApiError> {
        let res = self
            .post(
                "/api/secret/fallback",
                &json!({ "id": id, "confirmReplace": confirm_replace.confirmed() }),
            )?
            .send()
            .await
            .map_err(ApiError::from_reqwest)?;
        let bytes = res.bytes().await.map_err(ApiError::from_reqwest)?;
        let j: Value = lucid_base::json::from_slice(&bytes).map_err(ApiError::from)?;
        match j["data"]["path"].as_str() {
            Some(path) if !path.is_empty() => Ok(SecretFallbackFile {
                path: path.to_owned(),
            }),
            _ => Err(ApiError::Refused(
                j["error"]
                    .as_str()
                    .unwrap_or("the text file could not be prepared")
                    .to_owned(),
            )),
        }
    }

    /// Wait until the fallback file was read and wiped, then store it (`secretFallbackWait`).
    pub async fn secret_fallback_wait(&self, id: &str) -> SecretCallResult {
        self.secret_store("/api/secret/fallback/wait", &json!({ "id": id }))
            .await
    }

    /// The enterprise manager prompt state (`secretManagerInfo`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn secret_manager_info(&self) -> Result<Option<SecretManagerInfo>, ApiError> {
        self.get_data("/api/secret/manager").await
    }

    /// Record the answer to the manager question (`secretManagerRecord`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn secret_manager_record(
        &self,
        answer: SecretManagerAnswer,
        name: Option<&str>,
        config: Option<&std::collections::BTreeMap<String, String>>,
    ) -> Result<Option<SecretManagerOutcome>, ApiError> {
        self.post_data(
            "/api/secret/manager",
            &body(json!({ "answer": answer, "name": name, "config": config })),
        )
        .await
    }

    /// Call a vault route and read its own `{ ok, data, error }` envelope (`vaultDest`), whatever the status. A body
    /// without `ok` answers `the engine answered HTTP <status>`; only a transport failure answers "the engine did not
    /// answer". `data` that is not a `T` is dropped; on an `ok` reply `error` then says so.
    pub async fn vault_dest<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        body: Option<&Value>,
    ) -> VaultEnvelope<T> {
        const NO_ANSWER: &str = "the engine did not answer";
        let rb = match body {
            Some(b) => self.post(path, b),
            None => Ok(self.get(path)),
        };
        let Ok(rb) = rb else {
            return VaultEnvelope::failed(NO_ANSWER);
        };
        let Ok(res) = rb.send().await else {
            return VaultEnvelope::failed(NO_ANSWER);
        };
        let status = res.status().as_u16();
        let mut envelope = match res.bytes().await.map(|b| lucid_base::json::from_slice(&b)) {
            Ok(Ok(Value::Object(m))) if m.contains_key("ok") => m,
            _ => return VaultEnvelope::failed(&format!("the engine answered HTTP {status}")),
        };
        let ok = envelope.get("ok") == Some(&Value::Bool(true));
        let mut error = match envelope.remove("error") {
            Some(Value::String(e)) => Some(e),
            _ => None,
        };
        let data = match envelope
            .remove("data")
            .map(serde_json::from_value::<Option<T>>)
        {
            Some(Ok(data)) => data,
            Some(Err(_)) if ok => {
                error = Some("the engine sent data that is not the expected shape".to_owned());
                None
            }
            _ => None,
        };
        VaultEnvelope { ok, data, error }
    }

    /// POST a secret-dialog route and map its answer to [`SecretCallResult`]. The dialog never sees a transport
    /// error as an exception: no JSON answer is a refusal with code `unreachable`, as in the bridge.
    async fn secret_store(&self, path: &str, body: &Value) -> SecretCallResult {
        const UNREACHABLE: &str = "the LUCID engine could not be reached";
        let Ok(rb) = self.post(path, body) else {
            return refused(UNREACHABLE, "unreachable");
        };
        let Ok(res) = rb.send().await else {
            return refused(UNREACHABLE, "unreachable");
        };
        let status = res.status().as_u16();
        let Ok(bytes) = res.bytes().await else {
            return refused(UNREACHABLE, "unreachable");
        };
        let Ok(mut j) = lucid_base::json::from_slice::<Value>(&bytes) else {
            return refused(UNREACHABLE, "unreachable");
        };
        if j["ok"] == true
            && let Ok(stored) = SecretStored::deserialize(&j["data"])
        {
            return SecretCallResult::Stored(stored);
        }
        let mut text = |key: &str| match j.get_mut(key).map(Value::take) {
            Some(Value::String(s)) => Some(s),
            _ => None,
        };
        SecretCallResult::Refused {
            error: text("error").unwrap_or_else(|| format!("the engine answered {status}")),
            code: text("code").unwrap_or_else(|| "refused".to_owned()),
        }
    }
}

fn refused(error: &str, code: &str) -> SecretCallResult {
    SecretCallResult::Refused {
        error: error.to_owned(),
        code: code.to_owned(),
    }
}

impl<T> VaultEnvelope<T> {
    fn failed(error: &str) -> Self {
        Self {
            ok: false,
            data: None,
            error: Some(error.to_owned()),
        }
    }
}
