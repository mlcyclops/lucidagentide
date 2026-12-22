// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `personal` route family of `bridge.ts`: the encrypted personal knowledge graph and its passphrase stores, the
//! CUI store, the chat-export import, the exports, the BYO-embeddings config and the memory snapshot.
//!
//! Every method here is a plain envelope call (`getData` / `post` in `bridge.ts`), so each returns
//! `Result<Option<T>, ApiError>`: `Ok(None)` where the bridge would return `null`.

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::{ApiError, Client};

/// Which view of the graph a call reads or sets (`PersonalScopeView`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum PersonalScope {
    /// Work facts only.
    Work,
    /// Personal facts only.
    Personal,
    /// The isolated CUI store.
    Cui,
    /// Work and personal together.
    Combined,
    /// A scope this client does not know. Sending it fails before any request.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

impl PersonalScope {
    /// The wire spelling, also the `scope` query value.
    const fn as_str(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Personal => "personal",
            Self::Cui => "cui",
            Self::Combined => "combined",
            Self::Unknown => "unknown",
        }
    }
}

/// A boolean toggle sent as a JSON `true` or `false`. A named type keeps the bool out of the signatures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Switch {
    /// Off (`false`).
    Off,
    /// On (`true`).
    On,
}

impl Switch {
    /// The JSON value of this toggle.
    const fn as_bool(self) -> bool {
        matches!(self, Self::On)
    }
}

/// Which passphrase `personalChangePassphrase` changes (`"main" | "cui"`). The engine treats any other value as main.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum PassphraseStore {
    /// The main personal store.
    Main,
    /// The isolated CUI store.
    Cui,
}

/// The auth mode of an embeddings endpoint (`EmbeddingsConfigView.authKind`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum EmbeddingsAuthKind {
    /// No credential is sent.
    #[default]
    None,
    /// A bearer token.
    Bearer,
    /// An API key in a named header.
    Apikey,
}

/// A chat-export vendor (`PersonalImportResult.vendor`, `PersonalImportEstimate.vendor`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ImportVendor {
    /// `ChatGPT` export.
    Openai,
    /// Claude export.
    Anthropic,
    /// Gemini export.
    Gemini,
    /// Grok export.
    Grok,
}

/// Which extractor an import used (`PersonalImportResult.extractor`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ImportExtractor {
    /// The offline heuristic.
    Heuristic,
    /// The model-backed extractor.
    Model,
}

/// The state of a background import job (`PersonalImportJob.state`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ImportState {
    /// Still running.
    Running,
    /// Finished.
    Done,
    /// Failed.
    Failed,
    /// Stopped by the user.
    Cancelled,
}

/// The kind of an audited export (`ExportEvent.kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ExportKind {
    /// A decrypted vault export.
    #[serde(rename = "vault")]
    Vault,
    /// The CUI records archive.
    #[serde(rename = "cui-archive")]
    CuiArchive,
}

/// A store a vault export may include (`personalExportVault` `scopes`). The engine drops any other value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ExportScope {
    /// The personal store.
    Personal,
    /// The work store.
    Work,
    /// The CUI store (included only when named).
    Cui,
}

/// Fact counts per scope (`PersonalStatus.counts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PersonalCounts {
    /// Work facts.
    pub work: u64,
    /// Personal facts.
    pub personal: u64,
    /// CUI facts.
    pub cui: u64,
}

/// `GET /api/personal` (`PersonalStatus`): the state of the personal graph and its CUI store.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the engine's PersonalStatus wire shape field for field"
)]
pub struct PersonalStatus {
    /// The graph is switched on.
    pub enabled: bool,
    /// The model-backed extractor is on.
    pub ai_extract: bool,
    /// A passphrase is set up.
    pub configured: bool,
    /// The store is unlocked.
    pub unlocked: bool,
    /// The scope in effect.
    pub scope: PersonalScope,
    /// Fact counts, `None` while locked.
    pub counts: Option<PersonalCounts>,
    /// The CUI store has a passphrase.
    pub cui_configured: bool,
    /// The CUI store is unlocked.
    pub cui_unlocked: bool,
    /// CUI facts still in the main store, awaiting `personalCuiMigrate`.
    pub legacy_cui_in_main: u64,
}

/// A `{ ok, error? }` answer (setup, unlock, passphrase, import cancel, forget).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct PersonalOutcome {
    /// The call succeeded.
    pub ok: bool,
    /// Why it was refused.
    pub error: Option<String>,
}

/// `personalCuiMigrate` answer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct PersonalCuiMigrateReply {
    /// The migration ran.
    pub ok: bool,
    /// Why it was refused.
    pub error: Option<String>,
    /// Facts moved into the CUI store.
    pub moved: Option<u64>,
    /// Entities moved into the CUI store.
    pub entities: Option<u64>,
}

/// `personalCuiDestroy` answer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PersonalCuiDestroyReply {
    /// The destruction ran.
    pub ok: bool,
    /// Why it was refused.
    pub error: Option<String>,
    /// The CUI store was destroyed.
    pub destroyed: Option<bool>,
    /// Facts that were destroyed.
    pub facts: Option<u64>,
}

/// `personalRelate` answer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct PersonalRelateReply {
    /// The relation was stored.
    pub ok: bool,
    /// Why it was refused.
    pub error: Option<String>,
    /// The new relation's id.
    pub id: Option<String>,
}

/// `personalUnrelate` answer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct PersonalUnrelateReply {
    /// The call succeeded.
    pub ok: bool,
    /// Why it was refused.
    pub error: Option<String>,
    /// Relations removed.
    pub removed: Option<u64>,
}

/// A node of the personal graph (`GraphNode`). Shared with the code graph of the knowledge family.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct GraphNode {
    /// Node id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Entity kind.
    pub kind: String,
    /// Trust label (`trusted | untrusted | suspicious | quarantined`).
    pub trust: String,
    /// Facts attached to the node.
    pub count: u64,
}

/// An edge of the personal graph (`GraphEdge`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct GraphEdge {
    /// Source node id.
    pub from: String,
    /// Target node id.
    pub to: String,
    /// Relation label.
    pub relation: String,
}

/// A fact on the personal graph (`GraphFact`). Its field names are `snake_case` on the wire, as in `bridge.ts`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct GraphFact {
    /// Fact id.
    pub id: String,
    /// The entity the fact is about.
    pub entity_id: String,
    /// The fact text.
    pub statement: String,
    /// Scope the fact belongs to.
    pub scope: String,
    /// Trust label.
    pub trust: String,
    /// Extractor confidence, 0 to 1.
    pub confidence: f64,
    /// Session the fact came from.
    pub session: Option<String>,
    /// When it was recorded (ISO 8601).
    pub at: String,
}

/// `GET /api/personal/graph` (`PersonalGraphData`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct PersonalGraphData {
    /// Nodes.
    pub nodes: Vec<GraphNode>,
    /// Edges.
    pub edges: Vec<GraphEdge>,
    /// Facts.
    pub facts: Vec<GraphFact>,
}

/// `personalImport` answer (`PersonalImportStart`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PersonalImportStart {
    /// The job started.
    pub ok: bool,
    /// The job id to poll and cancel with.
    pub job_id: Option<String>,
    /// Why it was refused.
    pub error: Option<String>,
}

/// The outcome of a finished import (`PersonalImportResult`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PersonalImportResult {
    /// The import ran.
    pub ok: bool,
    /// Why it failed.
    pub error: Option<String>,
    /// The detected vendor.
    pub vendor: Option<ImportVendor>,
    /// Conversations read.
    pub conversations: Option<u64>,
    /// Messages read.
    pub messages: Option<u64>,
    /// Facts learned.
    pub learned: Option<u64>,
    /// Messages the scanner blocked.
    pub blocked: Option<u64>,
    /// Messages skipped.
    pub skipped: Option<u64>,
    /// The extractor used.
    pub extractor: Option<ImportExtractor>,
    /// The user pressed Stop.
    pub cancelled: Option<bool>,
}

/// `GET /api/personal/import/status` (`PersonalImportJob`): one background import, polled for a live countdown.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PersonalImportJob {
    /// The job id.
    pub job_id: String,
    /// Where the job is.
    pub state: ImportState,
    /// The vendor, once detected. Open string: the engine's vendor set is wider than [`ImportVendor`].
    pub vendor: Option<String>,
    /// Messages processed so far.
    pub messages: u64,
    /// Messages in total.
    pub total_messages: u64,
    /// Conversations processed so far.
    pub conversations: u64,
    /// Conversations in total.
    pub total_conversations: u64,
    /// Facts learned so far.
    pub learned: u64,
    /// Messages blocked so far.
    pub blocked: u64,
    /// Start time, epoch milliseconds.
    pub started_at: u64,
    /// Last update, epoch milliseconds.
    pub updated_at: u64,
    /// Stop was pressed at this epoch time; the run is unwinding.
    pub cancel_requested_at: Option<u64>,
    /// The result once finished.
    pub result: Option<PersonalImportResult>,
    /// Why it failed.
    pub error: Option<String>,
}

/// `POST /api/personal/import/estimate` (`PersonalImportEstimate`): a read-only pre-import count.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PersonalImportEstimate {
    /// The export was read.
    pub ok: bool,
    /// Why it could not be read.
    pub error: Option<String>,
    /// The detected vendor.
    pub vendor: Option<ImportVendor>,
    /// Conversations in the export.
    pub conversations: Option<u64>,
    /// User messages in the export.
    pub user_messages: Option<u64>,
    /// Characters across the user messages.
    pub user_chars: Option<u64>,
}

/// The summary of one vault export or CUI archive (`ExportSummary`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ExportSummary {
    /// The export was written.
    pub ok: bool,
    /// Why it was refused.
    pub error: Option<String>,
    /// Where it was written.
    pub dest: Option<String>,
    /// Entities exported.
    pub entities: Option<u64>,
    /// Facts exported.
    pub facts: Option<u64>,
    /// Files written.
    pub files: Option<u64>,
    /// Bytes written.
    pub bytes: Option<u64>,
    /// The stores included.
    pub scopes: Option<Vec<String>>,
    /// CUI facts were included.
    pub included_cui: Option<bool>,
    /// SHA-256 of the payload.
    pub payload_sha256: Option<String>,
    /// SHA-256 of the manifest.
    pub manifest_sha256: Option<String>,
}

/// One row of the audited export history (`ExportEvent`). Its field names are `snake_case` on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct ExportEvent {
    /// Event id.
    pub id: String,
    /// Which export ran.
    pub kind: ExportKind,
    /// The stores included.
    pub scopes: Vec<String>,
    /// Entities exported.
    pub entity_count: u64,
    /// Facts exported.
    pub fact_count: u64,
    /// Files written.
    pub file_count: u64,
    /// SHA-256 of the payload.
    pub payload_sha256: String,
    /// SHA-256 of the manifest.
    pub manifest_sha256: Option<String>,
    /// Where it was written.
    pub dest: Option<String>,
    /// CUI facts were included.
    pub included_cui: bool,
    /// When it ran (ISO 8601).
    pub at: String,
}

/// The BYO-embeddings endpoint config (`EmbeddingsConfigView`, ADR-0221). Non-secret: the key lives in the vault
/// behind `vault_ref`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct EmbeddingsConfigView {
    /// Semantic search is on.
    pub enabled: bool,
    /// The endpoint base URL.
    pub base_url: String,
    /// The model name.
    pub model: String,
    /// The vector dimension.
    pub dim: u32,
    /// How the endpoint authenticates.
    pub auth_kind: EmbeddingsAuthKind,
    /// The header that carries the key, for `apikey`.
    pub header_name: Option<String>,
    /// The vault reference holding the key.
    pub vault_ref: Option<String>,
}

/// The embeddings status: `GET /api/embeddings-config` and the `POST` answer (`{ config, active, error? }`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct EmbeddingsStatus {
    /// The saved config, `None` when unset.
    pub config: Option<EmbeddingsConfigView>,
    /// A semantic index is live in this engine.
    pub active: bool,
    /// Why the save was refused (`POST` only).
    pub error: Option<String>,
}

/// The input of `POST /api/embeddings/test`: the values as typed, before saving.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct EmbeddingsTest {
    /// The endpoint base URL.
    pub base_url: String,
    /// The model name.
    pub model: String,
    /// How the endpoint authenticates.
    pub auth_kind: EmbeddingsAuthKind,
    /// The header that carries the key, for `apikey`.
    pub header_name: Option<String>,
    /// An inline key, so a test works before the config is saved. Never printed by `Debug`.
    pub secret: Option<String>,
}

impl fmt::Debug for EmbeddingsTest {
    /// Never prints the secret.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EmbeddingsTest")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("auth_kind", &self.auth_kind)
            .field("header_name", &self.header_name)
            .field("secret", &self.secret.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// `POST /api/embeddings/test` answer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct EmbeddingsTestReply {
    /// The endpoint answered with a vector.
    pub ok: bool,
    /// The dimension the model returned.
    pub dim: Option<u32>,
    /// Why the probe failed.
    pub error: Option<String>,
}

/// `POST /api/embeddings/reindex` answer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct EmbeddingsReindexReply {
    /// The re-index ran.
    pub ok: bool,
    /// Knowledge graphs indexed.
    pub kgs: Option<u64>,
    /// Pages indexed.
    pub pages: Option<u64>,
    /// Vectors stored.
    pub stored: Option<u64>,
    /// Why it did not run.
    pub error: Option<String>,
}

/// `GET /api/memory` (`MemorySnapshot`): the session, compaction, budget and harness view.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct MemorySnapshot {
    /// The live session, `None` when there is none.
    pub session: Option<MemorySession>,
    /// Compaction state, when a compaction has run.
    pub compaction: Option<BTreeMap<String, String>>,
    /// Budget readings.
    pub budgets: Option<Vec<MemoryBudget>>,
    /// The harness view.
    pub harness: Option<MemoryHarness>,
    /// AI-authored lines per model, repo and identity (`AiLocSummary`, `tools/memory_data.ts`). Opaque to this
    /// client: a `serde_json::Value`, kept whole.
    pub ai_loc: Option<serde_json::Value>,
}

/// The live session of a [`MemorySnapshot`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct MemorySession {
    /// Session file path.
    pub path: String,
    /// Model in use.
    pub model: String,
    /// Turns so far.
    pub turns: u64,
    /// Context window size.
    pub window: u64,
    /// Tokens in context now.
    pub current: u64,
    /// Peak tokens in context.
    pub peak: u64,
    /// Tokens per prompt.
    pub prompts: Vec<u64>,
    /// Prompt cache counters.
    pub cache: MemoryCache,
    /// Cost so far.
    pub cost: f64,
    /// Start time.
    pub started: String,
}

/// Prompt cache counters of a [`MemorySession`].
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct MemoryCache {
    /// Tokens read from cache.
    pub read: u64,
    /// Tokens written to cache.
    pub write: u64,
    /// Tokens sent fresh.
    pub fresh: u64,
    /// Cache hit ratio, 0 to 1.
    pub hit: f64,
}

/// One budget reading of a [`MemorySnapshot`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct MemoryBudget {
    /// The budget's label.
    pub label: String,
    /// Used so far.
    pub used: f64,
    /// Status word.
    pub status: String,
    /// Reset time, epoch milliseconds.
    pub resets_at: Option<u64>,
}

/// The harness part of a [`MemorySnapshot`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct MemoryHarness {
    /// Row counts.
    pub counts: MemoryCounts,
    /// Layer rows.
    pub layers: Vec<MemoryLayer>,
    /// Recent facts.
    pub facts: Vec<MemoryFact>,
    /// Gate totals.
    pub gate: MemoryGate,
}

/// Row counts of a [`MemoryHarness`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct MemoryCounts {
    /// Working rows.
    pub working: u64,
    /// Archived rows.
    pub archive: u64,
    /// Entities.
    pub entities: u64,
    /// Facts.
    pub facts: u64,
}

/// One layer row of a [`MemoryHarness`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct MemoryLayer {
    /// Layer name.
    pub layer: String,
    /// Row summary.
    pub rows: String,
    /// Detail text.
    pub detail: String,
}

/// One fact row of a [`MemoryHarness`]. Its field names are `snake_case` on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct MemoryFact {
    /// Entity name.
    pub entity: String,
    /// Fact text.
    pub statement: String,
    /// Trust label.
    pub trust_label: String,
}

/// Promotion gate totals of a [`MemoryHarness`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct MemoryGate {
    /// Promoted to semantic memory.
    pub promoted: u64,
    /// Blocked from promotion.
    pub blocked: u64,
}

/// The body shape shared by the relation calls.
#[derive(Serialize)]
struct RelateBody<'a> {
    from: &'a str,
    to: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    relation: Option<&'a str>,
}

/// The `{ jobId? }` body of `personalImportCancel`. An absent id is omitted, an empty one is sent.
#[derive(Serialize)]
struct CancelBody<'a> {
    #[serde(rename = "jobId", skip_serializing_if = "Option::is_none")]
    job_id: Option<&'a str>,
}

/// Options of `personalExportVault`. Every field is optional; an unset one is omitted from the body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ExportVaultOpts {
    /// The stores to include. The engine excludes CUI unless it is listed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scopes: Option<Vec<ExportScope>>,
    /// The destination path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dest: Option<String>,
    /// The reviewer's name, recorded in the audit trail.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
}

/// Options of `personalCuiArchive`. Every field is optional; an unset one is omitted from the body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct CuiArchiveOpts {
    /// The destination path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dest: Option<String>,
    /// The reviewer's name, recorded in the audit trail.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
}

impl Client {
    /// The memory snapshot (`memory`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn memory(&self) -> Result<Option<MemorySnapshot>, ApiError> {
        self.get_data("/api/memory").await
    }

    /// The BYO-embeddings config and whether a semantic index is live (`embeddingsConfig`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn embeddings_config(&self) -> Result<Option<EmbeddingsStatus>, ApiError> {
        self.get_data("/api/embeddings-config").await
    }

    /// Save (`Some`) or clear (`None`) the embeddings config (`setEmbeddingsConfig`). A refused save comes back as
    /// `error` in the status, not as an `Err`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn set_embeddings_config(
        &self,
        config: Option<&EmbeddingsConfigView>,
    ) -> Result<Option<EmbeddingsStatus>, ApiError> {
        self.post_data(
            "/api/embeddings-config",
            &serde_json::json!({ "config": config }),
        )
        .await
    }

    /// Probe an endpoint with one vector (`embeddingsTest`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn embeddings_test(
        &self,
        input: &EmbeddingsTest,
    ) -> Result<Option<EmbeddingsTestReply>, ApiError> {
        self.post_data("/api/embeddings/test", input).await
    }

    /// Rebuild every knowledge graph's semantic index (`embeddingsReindex`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn embeddings_reindex(&self) -> Result<Option<EmbeddingsReindexReply>, ApiError> {
        self.post_data("/api/embeddings/reindex", &serde_json::json!({}))
            .await
    }

    /// The personal graph's status (`personal`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal(&self) -> Result<Option<PersonalStatus>, ApiError> {
        self.get_data("/api/personal").await
    }

    /// Switch the personal graph on or off (`personalEnable`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_enable(
        &self,
        switch: Switch,
    ) -> Result<Option<PersonalStatus>, ApiError> {
        self.post_data(
            "/api/personal/enable",
            &serde_json::json!({ "enabled": switch.as_bool() }),
        )
        .await
    }

    /// Turn the model-backed extractor on or off (`personalAiExtract`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_ai_extract(
        &self,
        switch: Switch,
    ) -> Result<Option<PersonalStatus>, ApiError> {
        self.post_data(
            "/api/personal/ai-extract",
            &serde_json::json!({ "enabled": switch.as_bool() }),
        )
        .await
    }

    /// Set up the main store's passphrase (`personalSetup`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_setup(
        &self,
        passphrase: &str,
    ) -> Result<Option<PersonalOutcome>, ApiError> {
        self.post_data(
            "/api/personal/setup",
            &serde_json::json!({ "passphrase": passphrase }),
        )
        .await
    }

    /// Unlock the main store (`personalUnlock`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_unlock(
        &self,
        passphrase: &str,
    ) -> Result<Option<PersonalOutcome>, ApiError> {
        self.post_data(
            "/api/personal/unlock",
            &serde_json::json!({ "passphrase": passphrase }),
        )
        .await
    }

    /// Lock the main store (`personalLock`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_lock(&self) -> Result<Option<PersonalStatus>, ApiError> {
        self.post_data("/api/personal/lock", &serde_json::json!({}))
            .await
    }

    /// Change one store's passphrase (`personalChangePassphrase`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_change_passphrase(
        &self,
        which: PassphraseStore,
        current: &str,
        next: &str,
    ) -> Result<Option<PersonalOutcome>, ApiError> {
        self.post_data(
            "/api/personal/passphrase",
            &serde_json::json!({ "which": which, "current": current, "next": next }),
        )
        .await
    }

    /// Set the scope in effect (`personalScope`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_scope(
        &self,
        scope: PersonalScope,
    ) -> Result<Option<PersonalStatus>, ApiError> {
        self.post_data(
            "/api/personal/scope",
            &serde_json::json!({ "scope": scope }),
        )
        .await
    }

    /// Set up the CUI store's passphrase (`personalCuiSetup`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_cui_setup(
        &self,
        passphrase: &str,
    ) -> Result<Option<PersonalOutcome>, ApiError> {
        self.post_data(
            "/api/personal/cui/setup",
            &serde_json::json!({ "passphrase": passphrase }),
        )
        .await
    }

    /// Unlock the CUI store (`personalCuiUnlock`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_cui_unlock(
        &self,
        passphrase: &str,
    ) -> Result<Option<PersonalOutcome>, ApiError> {
        self.post_data(
            "/api/personal/cui/unlock",
            &serde_json::json!({ "passphrase": passphrase }),
        )
        .await
    }

    /// Lock the CUI store (`personalCuiLock`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_cui_lock(&self) -> Result<Option<PersonalStatus>, ApiError> {
        self.post_data("/api/personal/cui/lock", &serde_json::json!({}))
            .await
    }

    /// Move legacy CUI facts out of the main store into the CUI store (`personalCuiMigrate`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_cui_migrate(&self) -> Result<Option<PersonalCuiMigrateReply>, ApiError> {
        self.post_data("/api/personal/cui/migrate", &serde_json::json!({}))
            .await
    }

    /// Destroy the CUI store and record the destruction (`personalCuiDestroy`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_cui_destroy(&self) -> Result<Option<PersonalCuiDestroyReply>, ApiError> {
        self.post_data("/api/personal/cui/destroy", &serde_json::json!({}))
            .await
    }

    /// The graph, optionally for one scope (`personalGraph`). `None` sends no query string, as the bridge does
    /// without a scope.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_graph(
        &self,
        scope: Option<PersonalScope>,
    ) -> Result<Option<PersonalGraphData>, ApiError> {
        match scope {
            None => self.get_data("/api/personal/graph").await,
            Some(PersonalScope::Unknown) => Err(ApiError::unknown_value()),
            Some(s) => {
                self.get_data_query("/api/personal/graph", "scope", s.as_str())
                    .await
            }
        }
    }

    /// Forget one fact (`personalForget`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_forget(
        &self,
        fact_id: &str,
    ) -> Result<Option<PersonalOutcome>, ApiError> {
        self.post_data(
            "/api/personal/forget",
            &serde_json::json!({ "factId": fact_id }),
        )
        .await
    }

    /// Relate two visible nodes, optionally with a relation label (`personalRelate`). An absent `relation` is omitted
    /// from the body.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_relate(
        &self,
        from: &str,
        to: &str,
        relation: Option<&str>,
    ) -> Result<Option<PersonalRelateReply>, ApiError> {
        self.post_data("/api/personal/relate", &RelateBody { from, to, relation })
            .await
    }

    /// Remove relations between two nodes (`personalUnrelate`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_unrelate(
        &self,
        from: &str,
        to: &str,
        relation: Option<&str>,
    ) -> Result<Option<PersonalUnrelateReply>, ApiError> {
        self.post_data("/api/personal/unrelate", &RelateBody { from, to, relation })
            .await
    }

    /// Start a background import of a chat export at `path` (`personalImport`). `model` runs the model-backed
    /// extractor; the bridge sends it as a boolean.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_import(
        &self,
        path: &str,
        model: Switch,
    ) -> Result<Option<PersonalImportStart>, ApiError> {
        self.post_data(
            "/api/personal/import",
            &serde_json::json!({ "path": path, "model": model.as_bool() }),
        )
        .await
    }

    /// One import job, or the latest one when `job_id` is `None` or empty (`personalImportStatus`). The bridge's
    /// `jobId ? ... : ""` makes an empty id send no query string.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_import_status(
        &self,
        job_id: Option<&str>,
    ) -> Result<Option<PersonalImportJob>, ApiError> {
        match job_id.filter(|id| !id.is_empty()) {
            None => self.get_data("/api/personal/import/status").await,
            Some(id) => {
                self.get_data_query("/api/personal/import/status", "jobId", id)
                    .await
            }
        }
    }

    /// Stop an import job, or the latest one when `job_id` is `None` (`personalImportCancel`). Unlike the status
    /// query, an empty id is sent as `""`, as `bridge.ts` does.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_import_cancel(
        &self,
        job_id: Option<&str>,
    ) -> Result<Option<PersonalOutcome>, ApiError> {
        self.post_data("/api/personal/import/cancel", &CancelBody { job_id })
            .await
    }

    /// Estimate an export's size before a paid model import (`personalImportEstimate`). Read-only.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_import_estimate(
        &self,
        path: &str,
    ) -> Result<Option<PersonalImportEstimate>, ApiError> {
        self.post_data(
            "/api/personal/import/estimate",
            &serde_json::json!({ "path": path }),
        )
        .await
    }

    /// Export the vault, audited (`personalExportVault`). The options are the body as given.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_export_vault(
        &self,
        opts: &ExportVaultOpts,
    ) -> Result<Option<ExportSummary>, ApiError> {
        self.post_data("/api/personal/vault", opts).await
    }

    /// Write the CUI records archive, audited (`personalCuiArchive`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_cui_archive(
        &self,
        opts: &CuiArchiveOpts,
    ) -> Result<Option<ExportSummary>, ApiError> {
        self.post_data("/api/personal/cui-archive", opts).await
    }

    /// The audited export history, newest first as the engine lists it (`personalExports`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn personal_exports(&self) -> Result<Option<Vec<ExportEvent>>, ApiError> {
        self.get_data("/api/personal/exports").await
    }

    /// `GET path?key=value`, then the envelope's `data` (`getData` with a query string). The crate does not enable
    /// reqwest's `query` feature, so the one value is percent-encoded here.
    async fn get_data_query<T: DeserializeOwned>(
        &self,
        path: &str,
        key: &str,
        value: &str,
    ) -> Result<Option<T>, ApiError> {
        let mut encoded = String::with_capacity(value.len());
        for b in value.bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
                encoded.push(char::from(b));
            } else {
                let _ = write!(encoded, "%{b:02X}");
            }
        }
        let url = format!("{path}?{key}={encoded}");
        Self::read_data(
            self.get(&url)
                .send()
                .await
                .map_err(ApiError::from_reqwest)?,
        )
        .await
    }
}
