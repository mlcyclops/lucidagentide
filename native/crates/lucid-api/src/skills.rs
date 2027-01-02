// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `skills` route family of `bridge.ts`: MCP servers, skills (directory, import, inspect, Skill Studio, the active
//! skill), plugins (`.lplugin` install, run, stop, license, health) and the network whitelist with its egress posture.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{ApiError, Client};

/// The transport of an MCP server (`McpServerStatus.transport`, the upsert input).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum McpTransport {
    /// Streamable HTTP.
    Http,
    /// Server-sent events.
    Sse,
    /// A transport this client does not know. Sent back as `unknown`, which the engine refuses; never a panic.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// One configured MCP server, token redacted to its last four characters (`McpServerStatus`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct McpServerStatus {
    /// Stable id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// The transport.
    pub transport: McpTransport,
    /// The server URL.
    pub url: String,
    /// Whether the server is enabled.
    pub enabled: bool,
    /// A token is stored (the token itself never comes back).
    pub has_token: bool,
    /// The last four characters of the token, when one is stored.
    pub token_last4: Option<String>,
}

/// The body of `mcpUpsert`. Absent fields are not sent; `id` absent creates a new server. Its `Debug` gives the
/// length of the token.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct McpServerInput {
    /// The server to update, `None` to create.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Display name.
    pub name: String,
    /// The transport; the engine treats anything but `sse` as `http`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport: Option<McpTransport>,
    /// The server URL.
    pub url: String,
    /// The bearer token; stored by the engine, never echoed back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// Enabled flag.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

impl std::fmt::Debug for McpServerInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpServerInput")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("transport", &self.transport)
            .field("url", &self.url)
            .field("token_len", &self.token.as_ref().map(String::len))
            .field("enabled", &self.enabled)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::McpServerInput;

    #[test]
    fn debug_text_gives_the_length_of_the_token() {
        let input = McpServerInput {
            id: None,
            name: "Docs".to_owned(),
            transport: None,
            url: "https://mcp.example/sse".to_owned(),
            token: Some("tok-live-0042".to_owned()),
            enabled: Some(true),
        };
        let shown = format!("{input:?}");
        assert!(!shown.contains("0042"), "{shown}");
        assert!(shown.contains("token_len: Some(13)"), "{shown}");
    }
}

/// Where a skill comes from (`SKILL_ROOTS` in `desktop/skills_gov.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum SkillRoot {
    /// Shipped with the app.
    Bundled,
    /// Built in.
    Builtin,
    /// The project's `.omp/skills`.
    Project,
    /// The user's skills folder.
    User,
    /// The `.agents` folder.
    Agents,
    /// Supplied by an installed plugin.
    Plugin,
    /// A registry.
    Registry,
    /// A root this client does not know.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// The scan verdict of a skill (`TrustLabel`, invariant 7 of AGENTS.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum TrustLabel {
    /// Clean.
    Trusted,
    /// Not reviewed.
    Untrusted,
    /// Flagged; held for review.
    Suspicious,
    /// Blocked.
    Quarantined,
    /// A label this client does not know.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// The last scan of a discovered skill (`SkillScanView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SkillScanView {
    /// The verdict.
    pub trust: TrustLabel,
    /// Number of scanner findings.
    pub findings: u64,
    /// When the scan ran (the engine's timestamp string).
    pub at: String,
}

/// One row of the skill directory (`SkillView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SkillView {
    /// Skill name.
    pub name: String,
    /// Description.
    pub description: String,
    /// Where it is listed from.
    pub source: String,
    /// Root folder kind.
    pub root: SkillRoot,
    /// Scan verdict.
    pub trust: TrustLabel,
    /// How it is invoked.
    pub invocation: String,
    /// The user may remove it.
    pub removable: bool,
    /// The last scan, `None` when never scanned.
    pub scanned: Option<SkillScanView>,
}

/// A resource folder of a skill and the files in it (`SkillResourceView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct SkillResourceView {
    /// The folder.
    pub dir: String,
    /// The files in it.
    pub files: Vec<String>,
}

/// The inspect answer for one skill (`SkillInspectView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SkillInspectView {
    /// The call succeeded.
    pub ok: bool,
    /// Skill name.
    pub name: String,
    /// Root folder kind.
    pub root: Option<SkillRoot>,
    /// Scan verdict.
    pub trust: Option<TrustLabel>,
    /// The skill body.
    pub body: Option<String>,
    /// Resource folders.
    pub resources: Option<Vec<SkillResourceView>>,
    /// Where it came from.
    pub provenance: Option<String>,
    /// Why it failed, when `ok` is false.
    pub reason: Option<String>,
}

/// The rescan answer (`SkillRescanView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SkillRescanView {
    /// The call succeeded.
    pub ok: bool,
    /// Skill name.
    pub name: String,
    /// The skill still exists on disk.
    pub found: bool,
    /// New verdict.
    pub trust: Option<TrustLabel>,
    /// Scanner findings.
    pub findings: Option<u64>,
    /// The scan blocked the skill.
    pub blocked: Option<bool>,
    /// Why it failed or was blocked.
    pub reason: Option<String>,
}

/// The remove answer (`SkillRemoveView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SkillRemoveView {
    /// The call succeeded.
    pub ok: bool,
    /// Skill name.
    pub name: String,
    /// The skill was removed.
    pub removed: Option<bool>,
    /// Root it was removed from.
    pub root: Option<SkillRoot>,
    /// Why it was not removed.
    pub reason: Option<String>,
}

/// A model-drafted skill candidate (`SkillCandidateView`). Sent back as-is to `skillStudioDraft`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SkillCandidateView {
    /// Proposed name.
    pub name: String,
    /// Proposed description.
    pub description: String,
    /// Proposed body.
    pub body: String,
    /// Why the model proposed it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rationale: Option<String>,
}

/// The window Skill Studio analyzes (`"today" | "week"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum SkillStudioWindow {
    /// The last day.
    Today,
    /// The last week.
    Week,
    /// A window this client does not know. Sent back as `unknown`, which the engine refuses; never a panic.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// The Skill Studio analyze answer (`SkillStudioAnalyzeView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SkillStudioAnalyzeView {
    /// The window analyzed.
    pub window: SkillStudioWindow,
    /// The model that drafted the candidates.
    pub model: String,
    /// The candidates.
    pub candidates: Vec<SkillCandidateView>,
}

/// One file of a skill import (`skillImport`'s `files` element). The engine reads at most 20 per call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct SkillImportFile {
    /// File name.
    pub name: String,
    /// File content.
    pub content: String,
}

/// The per-file result of a gated skill import (`SkillImportResult`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SkillImportResult {
    /// The file was accepted.
    pub ok: bool,
    /// Skill name.
    pub name: String,
    /// The file was written.
    pub written: Option<bool>,
    /// Where it was written.
    pub path: Option<String>,
    /// The scan held it for review.
    pub blocked: Option<bool>,
    /// Why it was refused or held.
    pub reason: Option<String>,
    /// The scan verdict, as the engine sends it (a `TrustLabel` string).
    pub trust_label: Option<String>,
    /// Scanner findings.
    pub findings: Option<u64>,
}

/// The `skillImport` answer (`{ results }`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct SkillImportReply {
    /// One result per file, in order.
    pub results: Vec<SkillImportResult>,
}

/// Where an activated skill came from (`skillActivated`'s `source`). The engine maps anything else to `bundled`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum SkillActivationSource {
    /// Shipped with the app.
    Bundled,
    /// The project's skills.
    Project,
    /// Started by a task.
    Task,
}

/// The kind of a running plugin (`PluginKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum PluginKind {
    /// A web app at its own loopback origin.
    Web,
    /// A server.
    Server,
    /// A daemon.
    Daemon,
    /// A world.
    World,
    /// A kind this client does not know.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// The run state of a plugin (`PluginState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum PluginState {
    /// Installed, not running.
    Installed,
    /// Running.
    Running,
    /// Starting.
    Starting,
    /// Failed.
    Error,
    /// A state this client does not know.
    #[serde(other)]
    Unknown,
}

/// The gate that refused a plugin (`PluginGate`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum PluginGate {
    /// The manifest.
    Manifest,
    /// The package hash.
    Hash,
    /// The publisher signature.
    Signature,
    /// The Authenticode signature.
    Authenticode,
    /// The content scan.
    Scan,
    /// The download.
    Download,
    /// The private-file path.
    Private,
    /// A gate this client does not know.
    #[serde(other)]
    Unknown,
}

/// The tier of a plugin (`InstalledPluginView.tier`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum PluginTier {
    /// Paid.
    Premium,
    /// Free.
    Free,
    /// A tier this client does not know.
    #[serde(other)]
    Unknown,
}

/// The section a plugin belongs to (`InstalledPluginView.section`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum PluginSection {
    /// Civilian.
    Civilian,
    /// Government.
    Government,
    /// A section this client does not know.
    #[serde(other)]
    Unknown,
}

/// Where a plugin was installed from (`InstalledPluginView.source`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum PluginSource {
    /// The store catalog.
    Catalog,
    /// A private file the user picked.
    Private,
    /// A source this client does not know.
    #[serde(other)]
    Unknown,
}

/// One installed plugin (`InstalledPluginView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct InstalledPluginView {
    /// Plugin id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Installed version.
    pub version: String,
    /// Kind.
    pub kind: PluginKind,
    /// Tier.
    pub tier: PluginTier,
    /// Section.
    pub section: PluginSection,
    /// Run state.
    pub state: PluginState,
    /// The plugin's own loopback URL, while it runs.
    pub url: Option<String>,
    /// The last error.
    pub error: Option<String>,
    /// The manifest's license id, e.g. `LUCID-Premium-Plugin-1.0`. The text comes from [`Client::plugins_license`].
    pub license: String,
    /// The plugin registers agent tools (MCP) while it runs.
    pub has_mcp: bool,
    /// Installed from the store or privately.
    pub source: PluginSource,
    /// Signed by a publisher key baked into this build.
    pub signed: bool,
}

/// An optional add-on this build ships, offered and never installed by setup (`OfferedAddonView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct OfferedAddonView {
    /// Add-on id.
    pub id: String,
    /// Version offered.
    pub version: String,
}

/// The `pluginsList` answer (`PluginsListView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct PluginsListView {
    /// Installed plugins.
    pub plugins: Vec<InstalledPluginView>,
    /// Add-ons offered.
    pub offered: Vec<OfferedAddonView>,
}

/// The reply of an install (`PluginInstallView`): the engine's `ok` flag is the variant. Deserialized from the wire
/// shape; an `ok` reply without `id` or `version`, or a refusal without `gate` or `reason`, is a decode error.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "InstallWire")]
#[non_exhaustive]
pub enum PluginInstallView {
    /// Installed.
    Installed {
        /// Plugin id.
        id: String,
        /// Installed version.
        version: String,
        /// Signed by a baked-in publisher key.
        signed: Option<bool>,
    },
    /// A gate refused the package; nothing was installed.
    Refused {
        /// The gate that refused.
        gate: PluginGate,
        /// The user-facing reason.
        reason: String,
        /// The diagnostic file to send for support.
        log_path: Option<String>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstallWire {
    ok: bool,
    id: Option<String>,
    version: Option<String>,
    signed: Option<bool>,
    gate: Option<PluginGate>,
    reason: Option<String>,
    log_path: Option<String>,
}

impl TryFrom<InstallWire> for PluginInstallView {
    type Error = &'static str;

    fn try_from(w: InstallWire) -> Result<Self, Self::Error> {
        if w.ok {
            Ok(Self::Installed {
                id: w.id.ok_or("ok install without id")?,
                version: w.version.ok_or("ok install without version")?,
                signed: w.signed,
            })
        } else {
            Ok(Self::Refused {
                gate: w.gate.ok_or("refused install without gate")?,
                reason: w.reason.ok_or("refused install without reason")?,
                log_path: w.log_path,
            })
        }
    }
}

/// What a picked `.lplugin` file is, before anything installs (`PluginFileInspectView`). `sha256` names the reviewed
/// bytes to pass back to [`Client::plugins_install_file`]; `replaces` is the installed private version it would replace.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "InspectWire")]
#[non_exhaustive]
pub enum PluginFileInspectView {
    /// The file passed the inspection gates.
    Inspected {
        /// Plugin id.
        id: String,
        /// Display name.
        name: String,
        /// Version.
        version: String,
        /// Publisher name.
        publisher: String,
        /// Kind.
        kind: PluginKind,
        /// Permissions the plugin asks for.
        permissions: Vec<String>,
        /// Registers agent tools while it runs.
        has_mcp: bool,
        /// Signed by a publisher key.
        signed: bool,
        /// The signing key id.
        key_id: Option<String>,
        /// The package hash.
        sha256: String,
        /// The installed private version it would replace.
        replaces: Option<String>,
    },
    /// A gate refused the file.
    Refused {
        /// The gate that refused.
        gate: PluginGate,
        /// The user-facing reason.
        reason: String,
        /// The diagnostic file to send for support.
        log_path: Option<String>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InspectWire {
    ok: bool,
    id: Option<String>,
    name: Option<String>,
    version: Option<String>,
    publisher: Option<String>,
    kind: Option<PluginKind>,
    permissions: Option<Vec<String>>,
    has_mcp: Option<bool>,
    signed: Option<bool>,
    key_id: Option<String>,
    sha256: Option<String>,
    replaces: Option<String>,
    gate: Option<PluginGate>,
    reason: Option<String>,
    log_path: Option<String>,
}

impl TryFrom<InspectWire> for PluginFileInspectView {
    type Error = &'static str;

    fn try_from(w: InspectWire) -> Result<Self, Self::Error> {
        if w.ok {
            Ok(Self::Inspected {
                id: w.id.ok_or("ok inspect without id")?,
                name: w.name.ok_or("ok inspect without name")?,
                version: w.version.ok_or("ok inspect without version")?,
                publisher: w.publisher.ok_or("ok inspect without publisher")?,
                kind: w.kind.ok_or("ok inspect without kind")?,
                permissions: w.permissions.ok_or("ok inspect without permissions")?,
                has_mcp: w.has_mcp.ok_or("ok inspect without hasMcp")?,
                signed: w.signed.ok_or("ok inspect without signed")?,
                key_id: w.key_id,
                sha256: w.sha256.ok_or("ok inspect without sha256")?,
                replaces: w.replaces,
            })
        } else {
            Ok(Self::Refused {
                gate: w.gate.ok_or("refused inspect without gate")?,
                reason: w.reason.ok_or("refused inspect without reason")?,
                log_path: w.log_path,
            })
        }
    }
}

/// The reply of a start (`PluginStartView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "ResultWire")]
#[non_exhaustive]
pub enum PluginStartView {
    /// Running, at `url`.
    Started {
        /// The plugin's loopback URL.
        url: String,
    },
    /// Not started.
    Failed {
        /// Why.
        error: String,
    },
}

/// The reply of a stop, uninstall, and similar action (`PluginActionView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "ResultWire")]
#[non_exhaustive]
pub enum PluginActionView {
    /// Done.
    Done,
    /// Not done.
    Failed {
        /// Why.
        error: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResultWire {
    ok: bool,
    url: Option<String>,
    error: Option<String>,
}

impl TryFrom<ResultWire> for PluginStartView {
    type Error = &'static str;

    fn try_from(w: ResultWire) -> Result<Self, Self::Error> {
        if w.ok {
            Ok(Self::Started {
                url: w.url.ok_or("ok start without url")?,
            })
        } else {
            Ok(Self::Failed {
                error: w.error.ok_or("failed start without error")?,
            })
        }
    }
}

impl TryFrom<ResultWire> for PluginActionView {
    type Error = &'static str;

    fn try_from(w: ResultWire) -> Result<Self, Self::Error> {
        if w.ok {
            Ok(Self::Done)
        } else {
            Ok(Self::Failed {
                error: w.error.ok_or("failed action without error")?,
            })
        }
    }
}

/// The license text of one plugin (`PluginLicenseView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PluginLicenseView {
    /// The call succeeded.
    pub ok: bool,
    /// Plugin id.
    pub id: Option<String>,
    /// Version.
    pub version: Option<String>,
    /// The license text.
    pub text: Option<String>,
    /// Why it failed.
    pub error: Option<String>,
}

/// The status of one purchase against the disk (`PluginHealthItem.status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum PluginHealthStatus {
    /// Present and intact.
    Ok,
    /// Gone from disk.
    Missing,
    /// Present but damaged.
    Broken,
    /// A status this client does not know.
    #[serde(other)]
    Unknown,
}

/// One purchase the install ledger records, against the disk (`PluginHealthItem`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PluginHealthItem {
    /// Plugin id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Kind.
    pub kind: PluginKind,
    /// Version.
    pub version: String,
    /// Disk status.
    pub status: PluginHealthStatus,
    /// What is wrong.
    pub problem: Option<String>,
    /// A verified backup exists to restore from.
    pub backup: bool,
    /// Why a restore from backup failed.
    pub restore_problem: Option<String>,
}

/// One reinstall the engine made from a backup since it started (`PluginRepairView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PluginRepairView {
    /// Plugin id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Kind.
    pub kind: PluginKind,
    /// Version reinstalled.
    pub version: String,
    /// When (the engine's timestamp string).
    pub at: String,
}

/// The `pluginsHealth` and `pluginsRestore` answer (`PluginHealthView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PluginHealthView {
    /// Every purchase.
    pub items: Vec<PluginHealthItem>,
    /// Ids that need restoring.
    pub needs_restore: Vec<String>,
    /// Reinstalls since start.
    pub repairs: Vec<PluginRepairView>,
}

/// The transport of a whitelist entry's kind (`WhitelistEntryView.kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum WhitelistKind {
    /// A domain pattern.
    Domain,
    /// An IP address or range.
    Ip,
    /// A kind this client does not know. Sent back as `unknown`, which the engine refuses; never a panic.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// The zone of a whitelist entry (`WhitelistEntryView.zone`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum WhitelistZone {
    /// Internal network.
    Internal,
    /// External network.
    External,
    /// A zone this client does not know. Sent back as `unknown`, which the engine refuses; never a panic.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// The scope of a whitelist entry (`WhitelistEntryView.scope`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum WhitelistScope {
    /// Every session.
    Always,
    /// One project.
    Project,
    /// One loop.
    Loop,
    /// A scope this client does not know. Sent back as `unknown`, which the engine refuses; never a panic.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// The credential reference of a whitelist entry. Holds only an opaque `vaultRef`, never the secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct WhitelistAuth {
    /// The auth kind, as the engine names it.
    pub kind: String,
    /// The vault reference.
    pub vault_ref: String,
    /// The user name, when the auth has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// The header the credential rides in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    /// A free-text note.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A curated network-whitelist entry (`WhitelistEntryView`, ADR-0106). Non-secret.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct WhitelistEntryView {
    /// Entry id.
    pub id: String,
    /// Domain or IP.
    pub kind: WhitelistKind,
    /// The pattern to match.
    pub pattern: String,
    /// The zone.
    pub zone: WhitelistZone,
    /// The scope.
    pub scope: WhitelistScope,
    /// The project it binds to, for a project-scoped entry.
    pub project: Option<String>,
    /// The call budget, when one is set.
    pub call_budget: Option<u64>,
    /// The credential reference, when one is set.
    pub auth: Option<WhitelistAuth>,
    /// When it was added (epoch milliseconds).
    pub added_at: Option<u64>,
}

/// The body of `whitelistUpsert`: a partial entry. A field left `None` is not sent; `Some(None)` sends `null`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct WhitelistEntryPatch {
    /// The entry to update; absent creates one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Domain or IP.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<WhitelistKind>,
    /// The pattern.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    /// The zone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zone: Option<WhitelistZone>,
    /// The scope.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<WhitelistScope>,
    /// The project; `Some(None)` clears it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<Option<String>>,
    /// The call budget; `Some(None)` clears it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_budget: Option<Option<u64>>,
    /// The credential reference; `Some(None)` clears it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth: Option<Option<WhitelistAuth>>,
    /// When it was added.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added_at: Option<u64>,
}

/// The egress posture (`EgressPostureView`, ADR-0108): the two toggles and whether an enterprise policy locks them.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct EgressPostureView {
    /// Allow all egress.
    pub allow_all: bool,
    /// Allow web search.
    pub allow_web_search: bool,
    /// A managed policy locks the toggles.
    pub managed_locked: bool,
    /// The network store files that could not be read; while there is one, every site asks.
    #[serde(default)]
    pub unreadable: Vec<String>,
}

/// The body of `setWhitelistPosture`: only the toggles set are sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct EgressPostureUpdate {
    /// Allow all egress.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_all: Option<bool>,
    /// Allow web search.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_web_search: Option<bool>,
}

/// `encodeURIComponent`: every byte except `A-Z a-z 0-9 - _ . ! ~ * ' ( )` as `%XX`, uppercase hex.
fn encode_component(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(b >> 4)]));
            out.push(char::from(HEX[usize::from(b & 0x0f)]));
        }
    }
    out
}

impl Client {
    /// The configured MCP servers (`mcpList`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn mcp_list(&self) -> Result<Option<Vec<McpServerStatus>>, ApiError> {
        self.get_data("/api/mcp").await
    }

    /// Create or update an MCP server (`mcpUpsert`). The engine restarts omp so it re-reads the servers.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn mcp_upsert(
        &self,
        server: &McpServerInput,
    ) -> Result<Option<McpServerStatus>, ApiError> {
        self.post_data("/api/mcp", server).await
    }

    /// Remove an MCP server (`mcpRemove`). The answer is opaque to the client.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn mcp_remove(&self, id: &str) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/mcp/remove", &json!({ "id": id }))
            .await
    }

    /// Enable or disable an MCP server (`mcpToggle`). The answer is opaque to the client.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "mirrors the engine's enabled flag on the wire"
    )]
    pub async fn mcp_toggle(&self, id: &str, enabled: bool) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/mcp/toggle", &json!({ "id": id, "enabled": enabled }))
            .await
    }

    /// Persist native skill governance (`saveNativeSkillOverrides`). Unlike the fail-soft reads, a failed save is
    /// an error, so the caller can block.
    ///
    /// # Errors
    ///
    /// [`ApiError::Refused`] with the engine's words (or "Could not save native skill settings") when the
    /// answer is not 2xx or not `ok`; transport and decode errors as [`Client::get_data`].
    pub async fn save_native_skill_overrides(
        &self,
        overrides: &std::collections::BTreeMap<String, bool>,
    ) -> Result<(), ApiError> {
        #[derive(Deserialize)]
        struct Saved {
            ok: Option<bool>,
            error: Option<String>,
        }
        let res = self
            .post("/api/skills", &json!({ "overrides": overrides }))?
            .send()
            .await
            .map_err(ApiError::from_reqwest)?;
        let status_ok = res.status().is_success();
        let bytes = res.bytes().await.map_err(ApiError::from_reqwest)?;
        // `response.json()` of a null body is null, which the bridge then reads as a failure.
        let saved: Option<Saved> = lucid_base::json::from_slice(&bytes).map_err(ApiError::from)?;
        match saved {
            Some(Saved { ok: Some(true), .. }) if status_ok => Ok(()),
            s => Err(ApiError::Refused(
                s.and_then(|s| s.error)
                    .filter(|e| !e.is_empty())
                    .unwrap_or_else(|| "Could not save native skill settings".to_owned()),
            )),
        }
    }

    /// The skill directory (`skills`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn skills(&self) -> Result<Option<Vec<SkillView>>, ApiError> {
        self.get_data("/api/skills").await
    }

    /// Import dropped `.md` skill files; each is scanned at the gate (`skillImport`). The engine reads at most 20 files
    /// per call and drops the rest silently.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn skill_import(
        &self,
        files: &[SkillImportFile],
    ) -> Result<Option<SkillImportReply>, ApiError> {
        self.post_data("/api/skills/import", &json!({ "files": files }))
            .await
    }

    /// Inspect one skill (`skillInspect`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn skill_inspect(&self, name: &str) -> Result<Option<SkillInspectView>, ApiError> {
        self.post_data("/api/skills/inspect", &json!({ "name": name }))
            .await
    }

    /// Rescan one skill (`skillRescan`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn skill_rescan(&self, name: &str) -> Result<Option<SkillRescanView>, ApiError> {
        self.post_data("/api/skills/rescan", &json!({ "name": name }))
            .await
    }

    /// Remove one skill (`skillRemove`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn skill_remove(&self, name: &str) -> Result<Option<SkillRemoveView>, ApiError> {
        self.post_data("/api/skills/remove", &json!({ "name": name }))
            .await
    }

    /// Analyze recent work into candidate skills (`skillStudioAnalyze`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn skill_studio_analyze(
        &self,
        window: SkillStudioWindow,
    ) -> Result<Option<SkillStudioAnalyzeView>, ApiError> {
        self.post_data("/api/skill-studio/analyze", &json!({ "window": window }))
            .await
    }

    /// Codify one candidate through the import gate (`skillStudioDraft`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn skill_studio_draft(
        &self,
        candidate: &SkillCandidateView,
    ) -> Result<Option<SkillImportResult>, ApiError> {
        self.post_data(
            "/api/skill-studio/draft",
            &json!({ "candidate": {
                "name": candidate.name,
                "description": candidate.description,
                "body": candidate.body,
            } }),
        )
        .await
    }

    /// The installed plugins and the add-ons offered (`pluginsList`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn plugins_list(&self) -> Result<Option<PluginsListView>, ApiError> {
        self.get_data("/api/plugins").await
    }

    /// Install a plugin from a store URL, checking it is `expect_id` (`pluginsInstallFromUrl`). Runs under the server's
    /// extended idle limit; a large package can take minutes.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn plugins_install_from_url(
        &self,
        url: &str,
        expect_id: &str,
    ) -> Result<Option<PluginInstallView>, ApiError> {
        self.post_data(
            "/api/plugins/install-from-url",
            &json!({ "url": url, "expectId": expect_id }),
        )
        .await
    }

    /// Inspect a picked `.lplugin` file before install (`pluginsInspectFile`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn plugins_inspect_file(
        &self,
        path: &str,
    ) -> Result<Option<PluginFileInspectView>, ApiError> {
        self.post_data("/api/plugins/inspect-file", &json!({ "path": path }))
            .await
    }

    /// Install a picked file, after review of the bytes named by `sha256` (`pluginsInstallFile`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn plugins_install_file(
        &self,
        input: &PluginInstallFileInput,
    ) -> Result<Option<PluginInstallView>, ApiError> {
        self.post_data("/api/plugins/install-file", input).await
    }

    /// Install an offered add-on (`pluginsInstallOffered`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn plugins_install_offered(
        &self,
        id: &str,
    ) -> Result<Option<PluginInstallView>, ApiError> {
        self.post_data("/api/plugins/install-offered", &json!({ "id": id }))
            .await
    }

    /// Start an installed plugin (`pluginsStart`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn plugins_start(&self, id: &str) -> Result<Option<PluginStartView>, ApiError> {
        self.post_data("/api/plugins/start", &json!({ "id": id }))
            .await
    }

    /// Stop a running plugin (`pluginsStop`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn plugins_stop(&self, id: &str) -> Result<Option<PluginActionView>, ApiError> {
        self.post_data("/api/plugins/stop", &json!({ "id": id }))
            .await
    }

    /// Uninstall a plugin (`pluginsUninstall`). The bridge defaults `keep_data` to `true`: the plugin's data dir survives
    /// unless the user asks to delete it. The engine treats any `keepData` other than `false` as true.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "mirrors the engine's keepData flag on the wire"
    )]
    pub async fn plugins_uninstall(
        &self,
        id: &str,
        keep_data: bool,
    ) -> Result<Option<PluginActionView>, ApiError> {
        self.post_data(
            "/api/plugins/uninstall",
            &json!({ "id": id, "keepData": keep_data }),
        )
        .await
    }

    /// The license text of one plugin (`pluginsLicense`). The id is percent-encoded as `encodeURIComponent` does.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn plugins_license(&self, id: &str) -> Result<Option<PluginLicenseView>, ApiError> {
        self.get_data(&format!("/api/plugins/license?id={}", encode_component(id)))
            .await
    }

    /// The disk health of every purchase (`pluginsHealth`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn plugins_health(&self) -> Result<Option<PluginHealthView>, ApiError> {
        self.get_data("/api/plugins/health").await
    }

    /// Restore one plugin from its backup, or every damaged one when `id` is `None` or empty (`pluginsRestore`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn plugins_restore(
        &self,
        id: Option<&str>,
    ) -> Result<Option<PluginHealthView>, ApiError> {
        let body = match id.filter(|s| !s.is_empty()) {
            Some(id) => json!({ "id": id }),
            None => json!({}),
        };
        self.post_data("/api/plugins/restore", &body).await
    }

    /// Set the active bundled skill; its trusted prompt rides the next user turn (`setActiveSkill`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn set_active_skill(
        &self,
        name: &str,
        prompt: &str,
    ) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/skill", &json!({ "name": name, "prompt": prompt }))
            .await
    }

    /// Clear the active skill (`clearActiveSkill`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn clear_active_skill(&self) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/skill", &json!({ "clear": true }))
            .await
    }

    /// Record a skill activation as metadata-only telemetry (`skillActivated`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn skill_activated(
        &self,
        command: &str,
        name: &str,
        source: SkillActivationSource,
    ) -> Result<Option<Value>, ApiError> {
        self.post_data(
            "/api/skill/activated",
            &json!({ "command": command, "name": name, "source": source }),
        )
        .await
    }

    /// The network whitelist (`whitelistList`). `[]` when the engine answers without data.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn whitelist_list(&self) -> Result<Vec<WhitelistEntryView>, ApiError> {
        Ok(self.get_data("/api/whitelist").await?.unwrap_or_default())
    }

    /// Create or update a whitelist entry (`whitelistUpsert`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn whitelist_upsert(
        &self,
        entry: &WhitelistEntryPatch,
    ) -> Result<Option<WhitelistEntryView>, ApiError> {
        self.post_data("/api/whitelist", entry).await
    }

    /// Remove a whitelist entry (`whitelistRemove`). The answer is ignored, as in the bridge.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn whitelist_remove(&self, id: &str) -> Result<(), ApiError> {
        self.post_data::<Value>("/api/whitelist/remove", &json!({ "id": id }))
            .await?;
        Ok(())
    }

    /// The egress posture (`whitelistPosture`). When the engine answers without data the bridge's fallback applies:
    /// `allowAll` and `allowWebSearch` true, not managed (see PORTING.md, "Quirks kept").
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn whitelist_posture(&self) -> Result<EgressPostureView, ApiError> {
        Ok(self
            .get_data("/api/whitelist/posture")
            .await?
            .unwrap_or(EgressPostureView {
                allow_all: true,
                allow_web_search: true,
                managed_locked: false,
                unreadable: Vec::new(),
            }))
    }

    /// Set one or both egress toggles (`setWhitelistPosture`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn set_whitelist_posture(
        &self,
        patch: &EgressPostureUpdate,
    ) -> Result<Option<EgressPostureView>, ApiError> {
        self.post_data("/api/whitelist/posture", patch).await
    }
}

/// The body of `pluginsInstallFile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PluginInstallFileInput {
    /// The picked file.
    pub path: String,
    /// The hash of the reviewed bytes; the install fails if the file changed since review.
    pub sha256: String,
    /// Accept an unsigned package. The user decides this; the engine's gates still apply.
    pub accept_unsigned: bool,
}
