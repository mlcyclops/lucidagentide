// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The knowledge family: knowledge bases (`/api/kb/*`), KG workspace (`/api/kgw/*`), code graph and buddy
//! (`/api/codegraph*`, `/api/buddy/suggest`), agent talk (`/api/agent-talk`) and installed worlds (`/api/worlds/*`).

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{ApiError, Client};

/// `encodeURIComponent`: percent-encode every byte of the UTF-8 form except `A-Z a-z 0-9 - _ . ! ~ * ' ( )`.
pub(crate) fn encode_uri_component(s: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// Where an ingest block happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum KbBlockedStage {
    /// The source document was blocked.
    Source,
    /// One compiled page was blocked.
    Page,
    /// A stage this client does not know.
    #[serde(other)]
    Unknown,
}

/// One block the fail-closed ingest pipeline recorded.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KbBlockedView {
    /// Source or page.
    pub stage: KbBlockedStage,
    /// The page slug, for a page block.
    pub slug: Option<String>,
    /// Why it was blocked.
    pub reason: String,
    /// The trust label given.
    pub trust_label: String,
    /// Scanner findings count.
    pub findings: u64,
}

/// The outcome of one ingested document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum KbDocumentStatus {
    /// Compiled into pages.
    Compiled,
    /// Quarantined by the scanner.
    Quarantined,
    /// A status this client does not know.
    #[serde(other)]
    Unknown,
}

/// `POST /api/kb/ingest`'s `data`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KbIngestResultView {
    /// The document id, empty for an empty document.
    pub document_id: String,
    /// Compiled or quarantined.
    pub status: KbDocumentStatus,
    /// Pages compiled.
    pub pages_compiled: u64,
    /// Pages quarantined.
    pub pages_quarantined: u64,
    /// Links written.
    pub links: u64,
    /// The compiled page ids.
    pub page_ids: Vec<String>,
    /// Every block recorded.
    pub blocked: Vec<KbBlockedView>,
}

/// One document for [`Client::kb_ingest`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KbIngestDoc {
    /// Where it came from (a label; the engine defaults it to `document`).
    pub source_path: String,
    /// Title.
    pub title: String,
    /// The document text.
    pub text: String,
}

impl KbIngestDoc {
    /// A document from its source label, title and text.
    pub fn new(
        source_path: impl Into<String>,
        title: impl Into<String>,
        text: impl Into<String>,
    ) -> Self {
        Self {
            source_path: source_path.into(),
            title: title.into(),
            text: text.into(),
        }
    }
}

/// A retrieval mode. The engine answers `compiled` for an unknown request and upgrades to `hybrid` when vectors
/// exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum KbRetrieveMode {
    /// Semantic vectors only.
    Vector,
    /// Lexical over compiled pages.
    Compiled,
    /// Both.
    Hybrid,
    /// A mode this client does not know. Sent back as `unknown`, which the engine refuses; never a panic.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// The store a retrieved item came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum KbItemStore {
    /// The vector store.
    Vector,
    /// The compiled page store.
    Compiled,
    /// A store this client does not know.
    #[serde(other)]
    Unknown,
}

/// One retrieved passage.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KbRetrievedItemView {
    /// Which store answered.
    pub store: KbItemStore,
    /// Citation label.
    pub citation: String,
    /// Title.
    pub title: String,
    /// Passage text.
    pub text: String,
    /// Relevance score.
    pub score: f64,
    /// Trust label.
    pub trust_label: String,
}

/// `POST /api/kb/retrieve`'s `data`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KbRetrieveResultView {
    /// The mode actually used.
    pub mode: KbRetrieveMode,
    /// The passages.
    pub items: Vec<KbRetrievedItemView>,
    /// The passages wrapped for a prompt.
    pub wrapped: String,
}

/// A KB time. Most routes send the raw `DuckDB` `TIMESTAMP`, which arrives as `{ "micros": n }` since the epoch;
/// the graph snapshot sends text. Both come out as text.
fn timestamp<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Wire {
        Text(String),
        Micros { micros: i64 },
    }
    Ok(match Wire::deserialize(d)? {
        Wire::Text(s) => s,
        Wire::Micros { micros } => iso_utc(micros),
    })
}

/// Microseconds since the Unix epoch as ISO 8601 UTC, to the millisecond.
fn iso_utc(micros: i64) -> String {
    let millis = micros.div_euclid(1000);
    let secs = millis.div_euclid(1000);
    let (days, sod) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Howard Hinnant's `civil_from_days`.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        sod / 3600,
        sod / 60 % 60,
        sod % 60,
        millis.rem_euclid(1000)
    )
}

/// One compiled page (`GET /api/kb/page`'s `data`). Wire fields are `snake_case`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct KbPageView {
    /// Page id.
    pub page_id: String,
    /// Page kind.
    pub kind: String,
    /// Slug.
    pub slug: String,
    /// Title.
    pub title: String,
    /// Markdown body.
    pub body_md: String,
    /// Trust label.
    pub trust_label: String,
    /// Classification.
    pub classification: String,
    /// Created, ISO 8601.
    #[serde(deserialize_with = "timestamp")]
    pub created_at: String,
    /// Updated, ISO 8601.
    #[serde(deserialize_with = "timestamp")]
    pub updated_at: String,
}

/// A page without its body (`Omit<KbPageView, "body_md">`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct KbPageMetadataView {
    /// Page id.
    pub page_id: String,
    /// Page kind.
    pub kind: String,
    /// Slug.
    pub slug: String,
    /// Title.
    pub title: String,
    /// Trust label.
    pub trust_label: String,
    /// Classification.
    pub classification: String,
    /// Created, ISO 8601.
    #[serde(deserialize_with = "timestamp")]
    pub created_at: String,
    /// Updated, ISO 8601.
    #[serde(deserialize_with = "timestamp")]
    pub updated_at: String,
}

/// One link between pages. Wire fields are `snake_case`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct KbLinkView {
    /// Link id.
    pub link_id: String,
    /// Source page.
    pub from_page_id: String,
    /// Target page.
    pub to_page_id: String,
    /// Relation name.
    pub relation: String,
}

/// `GET /api/kb/graph`'s `data`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KbGraphView {
    /// The KG this snapshot belongs to.
    pub kg_id: String,
    /// Pages (maybe a capped subset).
    pub pages: Vec<KbPageMetadataView>,
    /// Links.
    pub links: Vec<KbLinkView>,
    /// Total pages in the KG.
    pub total_pages: u64,
    /// Total links in the KG.
    pub total_links: u64,
}

/// One named KG in the picker. Wire fields are `snake_case`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct KgListItemView {
    /// KG id.
    pub kg_id: String,
    /// Display name.
    pub name: String,
    /// Installed packs are read-only.
    pub read_only: bool,
    /// Where it came from (open set).
    pub source_kind: String,
}

/// The KG picker list. A mutation that failed validation still carries the list, plus `error`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KgListView {
    /// Every KG.
    pub kgs: Vec<KgListItemView>,
    /// The active KG, if any.
    pub active_id: Option<String>,
    /// The validation failure of a mutation.
    pub error: Option<String>,
}

/// The kind of folder a batch seed read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum KbSourceKind {
    /// An AI-vendor chat export.
    Chat,
    /// Obsidian markdown.
    Obsidian,
    /// A kind this client does not know.
    #[serde(other)]
    Unknown,
}

/// A finished batch seed's counts (`KbIngestJobResult` in `desktop/kb_ingest_job.ts`,
/// `Omit<KbBatchResultView, "ok" | "error">`). Every field is optional on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KbIngestJobResult {
    /// KG id.
    pub kg_id: Option<String>,
    /// KG name.
    pub kg_name: Option<String>,
    /// Folder kind.
    pub kind: Option<KbSourceKind>,
    /// Chat vendor (`null` for Obsidian).
    pub vendor: Option<String>,
    /// Documents processed.
    pub documents: Option<u64>,
    /// Documents in total.
    pub total_documents: Option<u64>,
    /// Documents available.
    pub available: Option<u64>,
    /// Documents skipped.
    pub skipped: Option<u64>,
    /// Pages compiled.
    pub pages_compiled: Option<u64>,
    /// Pages quarantined.
    pub pages_quarantined: Option<u64>,
    /// Documents quarantined.
    pub documents_quarantined: Option<u64>,
    /// Documents that errored.
    pub errored: Option<u64>,
    /// Links written.
    pub links: Option<u64>,
    /// The run was cancelled.
    pub cancelled: Option<bool>,
}

/// A batch seed result: `ok`, the friendly `error`, and the counts on success.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KbBatchResultView {
    /// Success.
    pub ok: bool,
    /// The failure message.
    pub error: Option<String>,
    /// The counts.
    #[serde(flatten)]
    pub result: KbIngestJobResult,
}

/// `POST /api/kb/ingest-batch`'s `data`: the background job started, or why not.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KbIngestStartView {
    /// Started.
    pub ok: bool,
    /// The job id on success.
    pub job_id: Option<String>,
    /// Target KG id.
    pub kg_id: Option<String>,
    /// Target KG name.
    pub kg_name: Option<String>,
    /// The failure message.
    pub error: Option<String>,
}

/// A batch seed job state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum KbIngestJobState {
    /// Running.
    Running,
    /// Finished.
    Done,
    /// Failed (see `error`).
    Failed,
    /// Cancelled.
    Cancelled,
    /// A state this client does not know.
    #[serde(other)]
    Unknown,
}

/// `GET /api/kb/ingest-batch/status`'s `data`: the current or last job.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KbIngestJobView {
    /// Job id.
    pub job_id: String,
    /// State.
    pub state: KbIngestJobState,
    /// Target KG id.
    pub kg_id: String,
    /// Target KG name.
    pub kg_name: String,
    /// Documents done.
    pub documents: u64,
    /// Documents in total.
    pub total_documents: u64,
    /// Pages compiled.
    pub pages_compiled: u64,
    /// Pages quarantined.
    pub pages_quarantined: u64,
    /// Documents quarantined.
    pub documents_quarantined: u64,
    /// Documents that errored.
    pub errored: u64,
    /// Start, epoch ms.
    pub started_at: u64,
    /// Last tick, epoch ms.
    pub updated_at: u64,
    /// The finished job's counts.
    pub result: Option<KbIngestJobResult>,
    /// The failure message.
    pub error: Option<String>,
}

/// `POST /api/kb/ingest-batch/cancel`'s `data` (`{ ok: boolean }`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct KbIngestCancelView {
    /// A running job was signalled.
    pub ok: bool,
}

/// One `POST /api/kb/ingest-batch`: seed a KG from a folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KbIngestBatchInput {
    /// The folder.
    pub path: String,
    /// Create and name a new KG.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Seed this KG (else the active one) when `name` is unset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kg_id: Option<String>,
}

impl KbIngestBatchInput {
    /// Seed the active KG from `path`; set `name` or `kg_id` to pick another.
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            ..Self::default()
        }
    }
}

/// One `POST /api/kb/pack/export`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KbPackExportInput {
    /// KG to export.
    pub kg_id: String,
    /// Destination folder.
    pub dest: String,
    /// Author.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Role.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Description.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl KbPackExportInput {
    /// Export `kg_id` into `dest` with no optional manifest fields.
    pub fn new(kg_id: impl Into<String>, dest: impl Into<String>) -> Self {
        Self {
            kg_id: kg_id.into(),
            dest: dest.into(),
            ..Self::default()
        }
    }
}

/// `POST /api/kb/pack/export`'s `data`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KbPackExportView {
    /// Success.
    pub ok: bool,
    /// The failure message.
    pub error: Option<String>,
    /// The written pack.
    pub path: Option<String>,
    /// The manifest was signed.
    pub signed: Option<bool>,
    /// Pages exported.
    pub pages: Option<u64>,
}

/// `POST /api/kb/pack/import` and `/api/kb/pack/install-from-url`'s `data`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KbPackImportView {
    /// Success.
    pub ok: bool,
    /// The failure message.
    pub error: Option<String>,
    /// The gate stage that refused (open set).
    pub stage: Option<String>,
    /// Installed KG id.
    pub kg_id: Option<String>,
    /// Installed KG name.
    pub kg_name: Option<String>,
    /// The pack was signed.
    pub signed: Option<bool>,
    /// Signing key id.
    pub key_id: Option<String>,
    /// Pages installed.
    pub pages: Option<u64>,
    /// Scanner findings.
    pub findings: Option<u64>,
    /// The diagnostic file of a failed import.
    pub log_path: Option<String>,
}

impl Client {
    /// Compile one document into the active KG (`kbIngest`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn kb_ingest(
        &self,
        doc: &KbIngestDoc,
    ) -> Result<Option<KbIngestResultView>, ApiError> {
        self.post_data("/api/kb/ingest", doc).await
    }

    /// Search the knowledge base (`kbRetrieve`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn kb_retrieve(
        &self,
        query: &str,
        mode: KbRetrieveMode,
    ) -> Result<Option<KbRetrieveResultView>, ApiError> {
        self.post_data("/api/kb/retrieve", &json!({ "query": query, "mode": mode }))
            .await
    }

    /// The page graph of `kg_id`, or of the active KG when `None` (`kbGraph`). `Some("")` sends `?kgId=`,
    /// which the engine treats as no KG.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn kb_graph(&self, kg_id: Option<&str>) -> Result<Option<KbGraphView>, ApiError> {
        match kg_id {
            None => self.get_data("/api/kb/graph").await,
            Some(id) => {
                self.get_data(&format!("/api/kb/graph?kgId={}", encode_uri_component(id)))
                    .await
            }
        }
    }

    /// One page of a named KG (`kbPage`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn kb_page(
        &self,
        kg_id: &str,
        page_id: &str,
    ) -> Result<Option<KbPageView>, ApiError> {
        self.get_data(&format!(
            "/api/kb/page?kgId={}&pageId={}",
            encode_uri_component(kg_id),
            encode_uri_component(page_id)
        ))
        .await
    }

    /// Every named KG and the active one (`kbList`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn kb_list(&self) -> Result<Option<KgListView>, ApiError> {
        self.get_data("/api/kb/list").await
    }

    /// Page count per KG id (`kbCounts`). An absent key means "not known". `None` when `data` or `data.pages`
    /// is missing or not an object; entries that are not numbers are dropped. As in JS, a `pages` array counts
    /// as an object and yields index keys (`"0"`, `"1"`, ...).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn kb_counts(
        &self,
    ) -> Result<Option<std::collections::BTreeMap<String, f64>>, ApiError> {
        let d: Option<serde_json::Value> = self.get_data("/api/kb/counts").await?;
        Ok(d.and_then(|d| counts_of(d.get("pages")?)))
    }

    /// Create a KG; the refreshed list, with `error` on a validation failure (`kbCreate`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn kb_create(&self, name: &str) -> Result<Option<KgListView>, ApiError> {
        self.post_data("/api/kb/create", &json!({ "name": name }))
            .await
    }

    /// Rename a KG; the refreshed list (`kbRename`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn kb_rename(&self, kg_id: &str, name: &str) -> Result<Option<KgListView>, ApiError> {
        self.post_data("/api/kb/rename", &json!({ "kgId": kg_id, "name": name }))
            .await
    }

    /// Make a KG active; the refreshed list (`kbActivate`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn kb_activate(&self, kg_id: &str) -> Result<Option<KgListView>, ApiError> {
        self.post_data("/api/kb/activate", &json!({ "kgId": kg_id }))
            .await
    }

    /// Start a background folder seed (`kbIngestBatch`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn kb_ingest_batch(
        &self,
        input: &KbIngestBatchInput,
    ) -> Result<Option<KbIngestStartView>, ApiError> {
        self.post_data("/api/kb/ingest-batch", input).await
    }

    /// The current or last seed job; `None` when there is none or `job_id` names another (`kbIngestStatus`).
    /// `None` and `Some("")` both send no query.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn kb_ingest_status(
        &self,
        job_id: Option<&str>,
    ) -> Result<Option<KbIngestJobView>, ApiError> {
        match job_id.filter(|j| !j.is_empty()) {
            None => self.get_data("/api/kb/ingest-batch/status").await,
            Some(j) => {
                self.get_data(&format!(
                    "/api/kb/ingest-batch/status?jobId={}",
                    encode_uri_component(j)
                ))
                .await
            }
        }
    }

    /// Cancel the running seed, or only `job_id` when given (`kbIngestCancel`). `None` sends `{}`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn kb_ingest_cancel(
        &self,
        job_id: Option<&str>,
    ) -> Result<Option<KbIngestCancelView>, ApiError> {
        let body = match job_id {
            Some(j) => json!({ "jobId": j }),
            None => json!({}),
        };
        self.post_data("/api/kb/ingest-batch/cancel", &body).await
    }

    /// Export a KG as a `.lkgpack` (`kbPackExport`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn kb_pack_export(
        &self,
        input: &KbPackExportInput,
    ) -> Result<Option<KbPackExportView>, ApiError> {
        self.post_data("/api/kb/pack/export", input).await
    }

    /// Import a `.lkgpack.zip`, `.lkgpack` folder or its `manifest.json` through the gate (`kbPackImport`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn kb_pack_import(&self, path: &str) -> Result<Option<KbPackImportView>, ApiError> {
        self.post_data("/api/kb/pack/import", &json!({ "path": path }))
            .await
    }

    /// Download a signed `.lkgpack.zip` and install it through the gate (`kbPackInstallFromUrl`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn kb_pack_install_from_url(
        &self,
        url: &str,
    ) -> Result<Option<KbPackImportView>, ApiError> {
        self.post_data("/api/kb/pack/install-from-url", &json!({ "url": url }))
            .await
    }
}

/// `kbCounts`' filter: an object (or array, by index) to its numeric entries; anything else `None`.
fn counts_of(pages: &serde_json::Value) -> Option<std::collections::BTreeMap<String, f64>> {
    use serde_json::Value;
    let num = |v: &Value| v.as_f64();
    match pages {
        Value::Object(m) => Some(
            m.iter()
                .filter_map(|(k, v)| Some((k.clone(), num(v)?)))
                .collect(),
        ),
        Value::Array(a) => Some(
            a.iter()
                .enumerate()
                .filter_map(|(i, v)| Some((i.to_string(), num(v)?)))
                .collect(),
        ),
        _ => None,
    }
}

#[cfg(test)]
mod kb_unit {
    use super::encode_uri_component;

    #[test]
    fn encode_matches_encode_uri_component() {
        assert_eq!(
            encode_uri_component("a b&c=d/é!~*'()-_."),
            "a%20b%26c%3Dd%2F%C3%A9!~*'()-_."
        );
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Code graph (`/api/codegraph`, `/api/codegraph/agent`)
// ---------------------------------------------------------------------------------------------------------------

/// Which code graph: the file import graph or the symbol (AST call/reference) graph (P-KG-SYM.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum CodeGraphLevel {
    /// The file import graph.
    File,
    /// The symbol graph.
    Symbol,
    /// A level this client does not know. Sent back as `unknown`, which the engine refuses; never a panic.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

impl CodeGraphLevel {
    /// The wire word (`file`, `symbol`), as sent in `?level=`. [`CodeGraphLevel::Unknown`] reads as `file`, the
    /// engine's own default for anything but `symbol`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Symbol => "symbol",
            Self::File | Self::Unknown => "file",
        }
    }
}

/// One graph node (`GraphNode`, shared with the personal graph).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct GraphNode {
    /// Node id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Node kind (open set: file, function, class, ...).
    pub kind: String,
    /// Trust label (open set; the code graphs send `trusted`).
    pub trust: String,
    /// Degree or mention count.
    pub count: u64,
}

/// One graph edge (`GraphEdge`, shared with the personal graph).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct GraphEdge {
    /// Source node id.
    pub from: String,
    /// Target node id.
    pub to: String,
    /// Relation name (open set).
    pub relation: String,
}

/// The workspace code graph at one level (`CodeGraphView`). An unbuilt graph reads `ingested: false`, zero counts
/// and empty lists.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CodeGraphView {
    /// The level this graph is.
    pub level: CodeGraphLevel,
    /// A stored graph exists.
    pub ingested: bool,
    /// The workspace root it was built from.
    pub root: String,
    /// Files scanned.
    pub file_count: u64,
    /// Symbols found (0 at the file level).
    pub symbol_count: u64,
    /// Edge count.
    pub edge_count: u64,
    /// Build time, epoch milliseconds (0 when never built).
    pub updated_at: u64,
    /// Nodes.
    pub nodes: Vec<GraphNode>,
    /// Edges.
    pub edges: Vec<GraphEdge>,
}

/// Whether the agent sees the code graph (the `codegraph_query` omp tool).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CodeGraphAgent {
    /// The tool is on.
    pub enabled: bool,
}

// ---------------------------------------------------------------------------------------------------------------
// Buddy (`/api/buddy/suggest`)
// ---------------------------------------------------------------------------------------------------------------

/// Which buddy: the main chat's or a fleet lane's (`BuddySurface`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum BuddySurface {
    /// The main chat.
    Main,
    /// A fleet lane (set [`BuddyRequest::lane_id`]).
    Lane,
}

/// What an agent is for (`AgentPurpose`, `agents_store.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum AgentPurpose {
    /// Building an app.
    App,
    /// Writing docs.
    Docs,
    /// Analysis.
    Analysis,
    /// Anything else.
    Other,
}

/// One `POST /api/buddy/suggest` (`BuddyRequest`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct BuddyRequest {
    /// Main chat or lane.
    pub surface: BuddySurface,
    /// The lane id, for [`BuddySurface::Lane`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lane_id: Option<String>,
    /// The agent's purpose, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purpose: Option<AgentPurpose>,
}

impl BuddyRequest {
    /// A request for `surface` with no lane and no purpose.
    pub fn new(surface: BuddySurface) -> Self {
        Self {
            surface,
            lane_id: None,
            purpose: None,
        }
    }
}

/// One next-step idea (`BuddyIdea`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct BuddyIdea {
    /// Idea id.
    pub id: String,
    /// Short title.
    pub title: String,
    /// The prompt it would send.
    pub prompt: String,
}

/// A buddy's read of what its agent is doing (`BuddyReply`). A refusal still arrives as `data` with `ok: false`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct BuddyReply {
    /// The read succeeded.
    pub ok: bool,
    /// Why not.
    pub error: Option<String>,
    /// The model that answered.
    pub model: Option<String>,
    /// One line on what the agent is doing.
    pub doing: String,
    /// Up to 3 ideas.
    pub ideas: Vec<BuddyIdea>,
    /// The agent's work failed the security scan; no model call was made.
    pub withheld: bool,
}

// ---------------------------------------------------------------------------------------------------------------
// Agent talk (`/api/agent-talk`)
// ---------------------------------------------------------------------------------------------------------------

/// What the user is talking to (`TalkTargetKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum TalkTargetKind {
    /// The main chat session.
    Main,
    /// A fleet lane (`lane_id`).
    Lane,
    /// One subagent run (`lane_id` = parent lane or `main`, `run_name`).
    Subagent,
    /// A simulated Visualize demo figure (`sample`, `lane_id` = demo node id).
    Sample,
}

/// The agent the user clicked (`TalkTarget`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TalkTarget {
    /// Target kind.
    pub kind: TalkTargetKind,
    /// Display name.
    pub name: String,
    /// Lane id (lane, subagent parent, demo node id).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lane_id: Option<String>,
    /// Subagent run name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_name: Option<String>,
    /// Short description of a demo figure (untrusted; the engine bounds it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample: Option<String>,
}

impl TalkTarget {
    /// A target of `kind` named `name`, with no ids set.
    pub fn new(kind: TalkTargetKind, name: impl Into<String>) -> Self {
        Self {
            kind,
            name: name.into(),
            lane_id: None,
            run_name: None,
            sample: None,
        }
    }
}

/// Who said a turn (`TalkTurn.role`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum TalkRole {
    /// The user.
    User,
    /// The agent.
    Agent,
}

/// One earlier turn (`TalkTurn`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct TalkTurn {
    /// Speaker.
    pub role: TalkRole,
    /// Text.
    pub text: String,
}

impl TalkTurn {
    /// A turn by `role`.
    pub fn new(role: TalkRole, text: impl Into<String>) -> Self {
        Self {
            role,
            text: text.into(),
        }
    }
}

/// One `POST /api/agent-talk` (`TalkRequest`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct TalkRequest {
    /// The user's question.
    pub text: String,
    /// Earlier turns, oldest first.
    pub history: Vec<TalkTurn>,
    /// Who is asked.
    pub target: TalkTarget,
}

impl TalkRequest {
    /// A request asking `target` `text`, with no history.
    pub fn new(text: impl Into<String>, target: TalkTarget) -> Self {
        Self {
            text: text.into(),
            history: Vec::new(),
            target,
        }
    }
}

/// A proposed action card (`AskAction`, `ask_lucid_actions.ts`). Agent talk sends only `prompt_lane`; `kind` and
/// `risk` are open strings and `params` stays raw JSON because its shape depends on `kind`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AskAction {
    /// Action id.
    pub id: String,
    /// Action kind (`spawn_lane`, `prompt_lane`, `add_orbit_task`, `open_view`, `set_setting`, `edit_image`).
    pub kind: String,
    /// Button label.
    pub label: String,
    /// Why it is proposed.
    pub why: String,
    /// Risk (`low`, `setting`, `write`, `command`, `external`).
    pub risk: String,
    /// Kind-specific parameters (`prompt_lane`: `{ laneId, text }`).
    pub params: serde_json::Value,
}

/// The agent's answer (`TalkReply`). A refusal arrives as `ok: false` with `error`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TalkReply {
    /// The agent answered.
    pub ok: bool,
    /// Why not.
    pub error: Option<String>,
    /// The model that answered.
    pub model: Option<String>,
    /// Plain spoken text, first person.
    pub reply: Option<String>,
    /// Proposed actions (only `prompt_lane`, validated and scanned).
    pub actions: Vec<AskAction>,
    /// Actions the engine dropped.
    pub actions_dropped: u64,
    /// Up to 3 follow-up questions.
    pub followups: Option<Vec<String>>,
    /// The agent's work failed the scan; no model call was made.
    pub withheld: bool,
}

impl TalkReply {
    /// The refusal `agentTalk` substitutes when the engine gives no `data`: `ok: false` with
    /// [`TalkReply::NO_ANSWER`], no actions, not withheld.
    pub const NO_ANSWER: &'static str = "The engine did not answer. Try again in a moment.";

    /// The bridge's fallback reply (see [`TalkReply::NO_ANSWER`]).
    pub fn no_answer() -> Self {
        Self {
            ok: false,
            error: Some(Self::NO_ANSWER.to_owned()),
            model: None,
            reply: None,
            actions: Vec::new(),
            actions_dropped: 0,
            followups: None,
            withheld: false,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Worlds (`/api/worlds*`, ADR-0648)
// ---------------------------------------------------------------------------------------------------------------

/// One installed world (`InstalledWorld`, `viz_world_api.ts`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct InstalledWorld {
    /// Package id (`world-christmas`).
    pub id: String,
    /// Version.
    pub version: String,
    /// Display name.
    pub name: String,
    /// Same-origin module URL (`/worlds/world-christmas/1.0.0/world.js`).
    pub module: String,
    /// World API version.
    pub api_version: u64,
    /// Install time (ISO string).
    pub installed_at: String,
}

/// The outcome of `worldImport`: the world on success, else the engine's reason.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct WorldImportResult {
    /// The world was installed.
    pub ok: bool,
    /// The installed world, when `ok`.
    pub world: Option<InstalledWorld>,
    /// The engine's reason, or `the engine answered <status>` when it gave none.
    pub error: Option<String>,
}

impl WorldImportResult {
    /// The error `worldImport` reports when the engine cannot be reached or its body is not JSON.
    pub const UNREACHABLE: &'static str = "the LUCID engine could not be reached";

    /// The bridge's unreachable result (see [`WorldImportResult::UNREACHABLE`]).
    pub fn unreachable() -> Self {
        Self {
            ok: false,
            world: None,
            error: Some(Self::UNREACHABLE.to_owned()),
        }
    }
}

/// The download path of an installed world's signed package (`worldExportUrl`), relative to the engine origin:
/// `/api/worlds/export?id=<id>`, plus `&t=<token>` when `token` is not empty, because a download link cannot set
/// the token header (the route is in the engine's query-token list). Both values are `encodeURIComponent`-encoded.
/// Join with [`Client::origin`] for an absolute URL.
pub fn world_export_url(id: &str, token: &str) -> String {
    let mut url = format!("/api/worlds/export?id={}", encode_uri_component(id));
    if !token.is_empty() {
        url.push_str("&t=");
        url.push_str(&encode_uri_component(token));
    }
    url
}

/// `{ worlds }` from `GET /api/worlds`.
#[derive(Deserialize)]
struct WorldsData {
    worlds: Option<Vec<InstalledWorld>>,
}

/// `{ ok, data: { world }, error }` from `POST /api/worlds/import`.
#[derive(Deserialize)]
struct ImportBody {
    ok: Option<serde_json::Value>,
    data: Option<ImportData>,
    error: Option<serde_json::Value>,
}

/// `data` of an import reply.
#[derive(Deserialize)]
struct ImportData {
    world: Option<InstalledWorld>,
}

/// `{ announced }` from `/api/worlds/update-notices`, read loosely as `announcedOf` does.
fn announced_of(d: Option<serde_json::Value>) -> Option<Vec<String>> {
    let mut d = d?;
    let serde_json::Value::Array(a) = d.get_mut("announced")?.take() else {
        return None;
    };
    Some(
        a.into_iter()
            .filter_map(|k| match k {
                serde_json::Value::String(s) => Some(s),
                _ => None,
            })
            .collect(),
    )
}

impl Client {
    /// The stored workspace code graph at `level` (`codeGraph`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn code_graph(
        &self,
        level: CodeGraphLevel,
    ) -> Result<Option<CodeGraphView>, ApiError> {
        self.get_data(&format!("/api/codegraph?level={}", level.as_str()))
            .await
    }

    /// (Re)build the workspace code graph at `level` and get it back (`codeGraphIngest`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn code_graph_ingest(
        &self,
        level: CodeGraphLevel,
    ) -> Result<Option<CodeGraphView>, ApiError> {
        self.post_data("/api/codegraph", &json!({ "level": level.as_str() }))
            .await
    }

    /// Whether the agent sees the code graph (`codeGraphAgent`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn code_graph_agent(&self) -> Result<Option<CodeGraphAgent>, ApiError> {
        self.get_data("/api/codegraph/agent").await
    }

    /// Turn the agent's code graph tool on or off (`setCodeGraphAgent`). The engine restarts its backend so the
    /// extension loads or unloads.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn set_code_graph_agent(
        &self,
        enabled: Toggle,
    ) -> Result<Option<CodeGraphAgent>, ApiError> {
        self.post_data(
            "/api/codegraph/agent",
            &json!({ "enabled": enabled.is_on() }),
        )
        .await
    }

    /// A buddy's read of what its agent is doing, with up to 3 ideas (`buddySuggest`). A bad request still answers
    /// with a `BuddyReply` of `ok: false`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn buddy_suggest(&self, req: &BuddyRequest) -> Result<Option<BuddyReply>, ApiError> {
        self.post_data("/api/buddy/suggest", req).await
    }

    /// Ask the agent the user clicked in Agent World about its work (`agentTalk`). An engine answer without `data`
    /// becomes [`TalkReply::no_answer`], never `None`; `.unwrap_or_else(|_| TalkReply::no_answer())` gives the
    /// bridge's never-failing reading.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn agent_talk(&self, req: &TalkRequest) -> Result<TalkReply, ApiError> {
        Ok(self
            .post_data("/api/agent-talk", req)
            .await?
            .unwrap_or_else(TalkReply::no_answer))
    }

    /// The installed worlds (`worldsList`). Empty when `data` or its `worlds` is missing.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn worlds_list(&self) -> Result<Vec<InstalledWorld>, ApiError> {
        Ok(self
            .get_data::<WorldsData>("/api/worlds")
            .await?
            .and_then(|d| d.worlds)
            .unwrap_or_default())
    }

    /// Install a signed world package (`worldImport`): the raw `bytes` with a JSON content type (the origin guard
    /// admits only that) and `filename` URI-encoded in `x-lucid-filename`. The HTTP status is not checked; it only
    /// words the error when the engine gives none.
    ///
    /// # Errors
    ///
    /// [`ApiError::Transport`] when the engine cannot be reached; [`ApiError::Decode`] when the body is not the
    /// reply shape. [`WorldImportResult::unreachable`] is the bridge's reading of both.
    pub async fn world_import(
        &self,
        bytes: Vec<u8>,
        filename: &str,
    ) -> Result<WorldImportResult, ApiError> {
        let res = self
            .post_bytes("/api/worlds/import", bytes)
            .header("x-lucid-filename", encode_uri_component(filename))
            .send()
            .await
            .map_err(ApiError::from_reqwest)?;
        let status = res.status().as_u16();
        let body = res.bytes().await.map_err(ApiError::from_reqwest)?;
        let j: ImportBody = crate::json::from_slice(&body).map_err(ApiError::Decode)?;
        if j.ok == Some(serde_json::Value::Bool(true))
            && let Some(world) = j.data.and_then(|d| d.world)
        {
            return Ok(WorldImportResult {
                ok: true,
                world: Some(world),
                error: None,
            });
        }
        let error = match j.error {
            Some(serde_json::Value::String(e)) => e,
            _ => format!("the engine answered {status}"),
        };
        Ok(WorldImportResult {
            ok: false,
            world: None,
            error: Some(error),
        })
    }

    /// Uninstall a world (`worldUninstall`). `true` only when the engine's `data` says `ok: true`; a world that is
    /// not installed reads `false`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn world_uninstall(&self, id: &str) -> Result<bool, ApiError> {
        let d: Option<serde_json::Value> = self
            .post_data("/api/worlds/uninstall", &json!({ "id": id }))
            .await?;
        Ok(d.is_some_and(|d| d.get("ok") == Some(&serde_json::Value::Bool(true))))
    }

    /// The world updates already announced, `<id>@<version>` keys (`worldUpdateNotices`). Non-string keys are
    /// dropped; `None` when `data` or `announced` is not there.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn world_update_notices(&self) -> Result<Option<Vec<String>>, ApiError> {
        Ok(announced_of(
            self.get_data("/api/worlds/update-notices").await?,
        ))
    }

    /// Replace the announced keys and get the engine's sanitized list back (`setWorldUpdateNotices`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn set_world_update_notices(
        &self,
        keys: &[String],
    ) -> Result<Option<Vec<String>>, ApiError> {
        Ok(announced_of(
            self.post_data("/api/worlds/update-notices", &json!({ "announced": keys }))
                .await?,
        ))
    }
}

/// The `postReply`/`postBytesReply` result (`KgwReply<T>` in `desktop/kgw_draft.ts`): `{ ok: true, data }` is `Ok`,
/// `{ ok: false, error }` is [`ApiError::Refused`] carrying the engine's words (or the "engine did not answer" line
/// when the reply had neither). Transport and decode failures, which the original folds into that same line, are
/// their own [`ApiError`] variants here.
pub type KgwReply<T> = Result<T, ApiError>;

/// The kind of a page in a draft (`DraftPage.kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum DraftPageKind {
    /// The world's summary page.
    Summary,
    /// A concept page.
    Concept,
    /// An entity page.
    Entity,
    /// A kind this client does not know. Sent back as `unknown`, which the engine refuses; never a panic.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// One page of a draft (`DraftPage`, `desktop/kgw_draft.ts`). Field names are the engine's, `body_md` stays snake.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DraftPage {
    /// The page's slug, unique within the draft.
    pub slug: String,
    /// What kind of page it is.
    pub kind: DraftPageKind,
    /// The page title.
    pub title: String,
    /// The page body, Markdown.
    pub body_md: String,
}

/// One proposed link between two pages (`DraftLink`). `from` and `to` are draft slugs or existing page ids.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DraftLink {
    /// The source page.
    pub from: String,
    /// The target page.
    pub to: String,
    /// The relation's words.
    pub relation: String,
}

/// A knowledge-world draft (`KgDraft`, `desktop/kgw_draft.ts`): what `/api/kgw/draft` and `/draft/refine` answer,
/// and what `/draft/refine` and `/draft/commit` take back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KgDraft {
    /// The target knowledge graph.
    pub kg_id: String,
    /// Its display name.
    pub kg_name: String,
    /// What the user asked to build.
    pub goal: String,
    /// The drafted pages.
    pub pages: Vec<DraftPage>,
    /// The drafted links.
    pub links: Vec<DraftLink>,
    /// Questions Mini Lucid asks back.
    pub questions: Vec<String>,
    /// What the security scan held back, in words.
    pub withheld: Vec<String>,
}

/// One knowledge graph a draft can go into (`KgwTarget`). Field names are the engine's snake case.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct KgwTarget {
    /// The graph's id.
    pub kg_id: String,
    /// Its display name.
    pub name: String,
    /// True when the graph takes no new pages.
    pub read_only: bool,
    /// Its page count, `None` when the engine could not count it (never a wrong zero).
    pub pages: Option<u64>,
}

/// `GET /api/kgw/targets`'s `data` (`KgwTargets`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct KgwTargets {
    /// The active graph's id, `None` when none is active.
    pub active: Option<String>,
    /// Every graph.
    pub kgs: Vec<KgwTarget>,
}

/// What `/api/kgw/draft/commit` added (`KgwCommitView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KgwCommitView {
    /// Draft slug to the new page's id.
    pub page_ids: std::collections::HashMap<String, String>,
    /// How many links were added.
    pub links: u64,
    /// Slugs the scan quarantined instead of adding.
    pub quarantined: Vec<String>,
    /// The graph the draft went into.
    pub kg_id: String,
    /// Its display name.
    pub kg_name: String,
}

/// A world asset's kind (`KgwAssetKind`, `desktop/kgw_assets.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum KgwAssetKind {
    /// An image.
    Image,
    /// A song or sound.
    Audio,
    /// A kind this client does not know. Sent back as `unknown`, which the engine refuses; never a panic.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

impl KgwAssetKind {
    /// The wire word (`image`, `audio`); `unknown` for [`KgwAssetKind::Unknown`], which the engine refuses.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Audio => "audio",
            Self::Unknown => "unknown",
        }
    }
}

/// Where a world asset came from (`KgwAssetOrigin`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum KgwAssetOrigin {
    /// A file the user uploaded.
    Upload,
    /// An image painted in the app.
    Painted,
    /// A track composed by `ElevenLabs` music.
    ElevenlabsMusic,
    /// An origin this client does not know.
    #[serde(other)]
    Unknown,
}

/// The origins an upload may claim (`kgwAssetUpload`'s `origin`: `"upload" | "painted"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum KgwUploadOrigin {
    /// A file the user picked.
    Upload,
    /// An image painted in the app.
    Painted,
}

impl KgwUploadOrigin {
    /// The `x-kgw-origin` header value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Upload => "upload",
            Self::Painted => "painted",
        }
    }
}

/// One stored world image or song (`KgwAsset`, `desktop/kgw_assets.ts`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KgwAsset {
    /// The asset id (24 hex characters and an extension).
    pub id: String,
    /// Image or audio.
    pub kind: KgwAssetKind,
    /// Its display name.
    pub name: String,
    /// Its MIME type.
    pub mime: String,
    /// Its size in bytes.
    pub bytes: u64,
    /// When it was stored, ISO 8601.
    pub created_at: String,
    /// Where it came from; absent on assets stored before origins were recorded.
    pub origin: Option<KgwAssetOrigin>,
}

/// The engine's load verdict (`SystemLevel`, `desktop/system_profile.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum SystemLevel {
    /// Room to work.
    Ok,
    /// Busy; heavy work should wait.
    Strained,
    /// Too loaded to start heavy work.
    Blocked,
    /// A level this client does not know.
    #[serde(other)]
    Unknown,
}

/// `GET /api/kgw/system`'s `data` (`KgwSystemView`): the `/api/system` verdict without the process list.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KgwSystemView {
    /// The verdict.
    pub level: SystemLevel,
    /// CPU busy percent, `None` when not yet measured.
    pub cpu_busy_pct: Option<f64>,
    /// Free memory in MB.
    #[serde(rename = "memFreeMB")]
    pub mem_free_mb: f64,
}

/// What `/api/kgw/asset/remove` answers on success.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct KgwRemoved {
    /// Always true on an `ok` reply.
    pub removed: bool,
}

/// What `/api/kgw/chat-file` answers on success.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct KgwChatFile {
    /// Where the engine saved the export.
    pub path: String,
}

/// `{ asset }`, unwrapped by `assetOf` in `bridge.ts`.
#[derive(Deserialize)]
struct AssetData {
    asset: KgwAsset,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DraftBody<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    kg_id: Option<&'a str>,
    goal: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    attachments: Option<&'a [String]>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RefineBody<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    kg_id: Option<&'a str>,
    draft: &'a KgDraft,
    instruction: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CommitBody<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    kg_id: Option<&'a str>,
    draft: &'a KgDraft,
}

/// The `/api/kgw/asset` GET path for an asset (`kgwAssetUrl`): an `<img>`/`<audio>` source cannot set a header, so
/// the token rides as `t` (the route is in `QUERY_TOKEN_ROUTES`, `desktop/dev.ts`). An empty `token` adds no `t`.
/// Relative to the engine's origin, as in the original; prefix [`Client::origin`] for an absolute URL.
pub fn kgw_asset_url(id: &str, token: &str) -> String {
    let mut url = format!("/api/kgw/asset?id={}", encode_uri_component(id));
    if !token.is_empty() {
        url.push_str("&t=");
        url.push_str(&encode_uri_component(token));
    }
    url
}

impl Client {
    /// `GET /api/kgw/targets`: the graphs a draft can go into (`kgwTargets`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn kgw_targets(&self) -> Result<Option<KgwTargets>, ApiError> {
        self.get_data("/api/kgw/targets").await
    }

    /// `POST /api/kgw/draft`: Mini Lucid drafts pages for `goal` (`kgwDraft`). `kg_id` `None` targets the active
    /// graph; `attachments` are attachment ids folded into the sources. `None` fields are left out of the body.
    ///
    /// # Errors
    ///
    /// As [`Client::post_reply`].
    pub async fn kgw_draft(
        &self,
        kg_id: Option<&str>,
        goal: &str,
        attachments: Option<&[String]>,
    ) -> KgwReply<KgDraft> {
        self.post_reply(
            "/api/kgw/draft",
            &DraftBody {
                kg_id,
                goal,
                attachments,
            },
        )
        .await
    }

    /// `POST /api/kgw/draft/refine`: rework `draft` by `instruction` (`kgwRefine`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_reply`].
    pub async fn kgw_refine(
        &self,
        kg_id: Option<&str>,
        draft: &KgDraft,
        instruction: &str,
    ) -> KgwReply<KgDraft> {
        self.post_reply(
            "/api/kgw/draft/refine",
            &RefineBody {
                kg_id,
                draft,
                instruction,
            },
        )
        .await
    }

    /// `POST /api/kgw/draft/commit`: add `draft` to the graph (`kgwCommit`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_reply`].
    pub async fn kgw_commit(
        &self,
        kg_id: Option<&str>,
        draft: &KgDraft,
    ) -> KgwReply<KgwCommitView> {
        self.post_reply("/api/kgw/draft/commit", &CommitBody { kg_id, draft })
            .await
    }

    /// `POST /api/kgw/asset` of raw bytes (`kgwAssetUpload`): `kind` in `x-kgw-kind`, the URI-encoded `name` in
    /// `x-lucid-filename`, `origin` in `x-kgw-origin` only when given. Answers the stored asset, unwrapped from
    /// `{ asset }`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_reply`].
    pub async fn kgw_asset_upload(
        &self,
        file: Vec<u8>,
        kind: KgwAssetKind,
        name: &str,
        origin: Option<KgwUploadOrigin>,
    ) -> KgwReply<KgwAsset> {
        let mut rb = self
            .post_bytes("/api/kgw/asset", file)
            .header("x-kgw-kind", kind.as_str())
            .header("x-lucid-filename", encode_uri_component(name));
        if let Some(o) = origin {
            rb = rb.header("x-kgw-origin", o.as_str());
        }
        let res = rb.send().await.map_err(ApiError::from_reqwest)?;
        Ok(Self::read_reply::<AssetData>(res).await?.asset)
    }

    /// `GET /api/kgw/assets[?kind=]`: the stored world assets, all kinds when `kind` is `None` (`kgwAssets`). An
    /// answer without a `data.assets` array reads as an empty list, as in the original.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`]; [`ApiError::Decode`] when an item of `assets` is not a [`KgwAsset`].
    pub async fn kgw_assets(&self, kind: Option<KgwAssetKind>) -> Result<Vec<KgwAsset>, ApiError> {
        let path = match kind {
            Some(k) => format!("/api/kgw/assets?kind={}", encode_uri_component(k.as_str())),
            None => "/api/kgw/assets".to_owned(),
        };
        let data: Option<serde_json::Value> = self.get_data(&path).await?;
        match data.and_then(|mut d| d.get_mut("assets").map(serde_json::Value::take)) {
            Some(a @ serde_json::Value::Array(_)) => {
                serde_json::from_value(a).map_err(ApiError::Decode)
            }
            _ => Ok(Vec::new()),
        }
    }

    /// `POST /api/kgw/asset/remove` (`kgwAssetRemove`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_reply`]; the engine refuses an id that is not stored.
    pub async fn kgw_asset_remove(&self, id: &str) -> KgwReply<KgwRemoved> {
        self.post_reply("/api/kgw/asset/remove", &json!({ "id": id }))
            .await
    }

    /// `POST /api/kgw/music`: `ElevenLabs` composes a track of `seconds` for `prompt` and the engine stores it
    /// (`kgwMusic`). Unwrapped from `{ asset }`. The engine lifts its idle limit for this route; no timeout is set.
    ///
    /// # Errors
    ///
    /// As [`Client::post_reply`].
    pub async fn kgw_music(
        &self,
        prompt: &str,
        seconds: f64,
        instrumental: Toggle,
    ) -> KgwReply<KgwAsset> {
        let d: AssetData = self
            .post_reply(
                "/api/kgw/music",
                &json!({ "prompt": prompt, "seconds": seconds, "instrumental": instrumental.is_on() }),
            )
            .await?;
        Ok(d.asset)
    }

    /// `POST /api/kgw/chat-file` of a chat export's raw bytes, the URI-encoded `name` in `x-lucid-filename`
    /// (`kgwChatFile`). Answers where the engine saved it.
    ///
    /// # Errors
    ///
    /// As [`Client::post_reply`].
    pub async fn kgw_chat_file(&self, file: Vec<u8>, name: &str) -> KgwReply<KgwChatFile> {
        let res = self
            .post_bytes("/api/kgw/chat-file", file)
            .header("x-lucid-filename", encode_uri_component(name))
            .send()
            .await
            .map_err(ApiError::from_reqwest)?;
        Self::read_reply(res).await
    }

    /// `GET /api/kgw/system`: the load verdict (`kgwSystem`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn kgw_system(&self) -> Result<Option<KgwSystemView>, ApiError> {
        self.get_data("/api/kgw/system").await
    }
}

/// Where a groom reads from (`KgwGroomSource`, tagged by `kind`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
#[non_exhaustive]
pub enum KgwGroomSource {
    /// A local folder.
    Folder {
        /// Folder path.
        path: String,
    },
    /// A set of local files.
    Files {
        /// File paths.
        paths: Vec<String>,
    },
    /// A file uploaded earlier (see `kgwChatFile`).
    Upload {
        /// Uploaded file path.
        path: String,
    },
    /// A web page.
    Url {
        /// The URL.
        url: String,
    },
    /// Another knowledge graph.
    Kg {
        /// Its id.
        #[serde(rename = "kgId")]
        kg_id: String,
    },
}

/// How many documents a groom reads (`KgwGroomDepth`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum KgwGroomDepth {
    /// Up to 40 documents.
    Standard,
    /// Up to 120 documents (a tier perk).
    Deep,
}

/// What started a groom (`KgwGroomStart["reason"]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum KgwGroomReason {
    /// The lure prompt.
    Lure,
    /// The rod tool.
    Rod,
    /// Started by hand.
    Manual,
}

/// `POST /api/kgw/groom`'s body (`KgwGroomStart`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KgwGroomStart {
    /// What to read.
    pub source: KgwGroomSource,
    /// The graph to groom.
    pub kg_id: String,
    /// How deep to read.
    pub depth: KgwGroomDepth,
    /// What started it.
    pub reason: KgwGroomReason,
}

/// The `kgwGroomStart` answer: `{ jobId } | { error }`. A refusal is a value, never an [`ApiError`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum KgwGroomStarted {
    /// The job started.
    Started {
        /// Its id.
        job_id: String,
    },
    /// The engine refused, with its message.
    Error(String),
}

/// The `kgwGroomCommit` answer: `KgwGroomCommitView | { error }`. A refusal is a value, never an [`ApiError`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum KgwGroomCommitted {
    /// Counts written.
    Committed(KgwGroomCommitView),
    /// The engine refused, with its message.
    Error(String),
}

/// A groom job's lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum KgwGroomState {
    /// Running.
    Running,
    /// Finished.
    Done,
    /// Failed (see `error`).
    Failed,
    /// Cancelled.
    Cancelled,
    /// A state this client does not know.
    #[serde(other)]
    Unknown,
}

/// A groom job's phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum KgwGroomPhase {
    /// Reading documents.
    Reading,
    /// Asking the model.
    Thinking,
    /// Screening finds.
    Screening,
    /// Finished.
    Done,
    /// A phase this client does not know.
    #[serde(other)]
    Unknown,
}

/// Counts of finds so far (`KgwGroomStatusView["found"]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct KgwGroomFound {
    /// Proposed links.
    pub links: u64,
    /// Proposed facts.
    pub facts: u64,
    /// Proposed pages.
    pub pages: u64,
}

/// A groom job's progress (`KgwGroomStatusView`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KgwGroomStatusView {
    /// Job id.
    pub job_id: String,
    /// Lifecycle state.
    pub state: KgwGroomState,
    /// Current phase.
    pub phase: KgwGroomPhase,
    /// Documents read.
    pub docs: u64,
    /// Documents to read.
    pub total: u64,
    /// Finds so far.
    pub found: KgwGroomFound,
    /// Finds withheld by screening.
    pub withheld: u64,
    /// Start time, epoch milliseconds.
    pub started_at: f64,
    /// Seconds left, when known.
    pub eta_sec: Option<f64>,
    /// Failure message, when failed.
    pub error: Option<String>,
}

/// A page reference inside a proposed link.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct KgwGroomPageRef {
    /// Page id.
    pub id: String,
    /// Page title.
    pub title: String,
}

/// A proposed link (`KgwGroomLink`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct KgwGroomLink {
    /// Proposal id (what `accept` names).
    pub id: String,
    /// Source page.
    pub from: KgwGroomPageRef,
    /// Target page.
    pub to: KgwGroomPageRef,
    /// The relation.
    pub relation: String,
    /// Why it was proposed.
    pub why: String,
    /// Supporting citation.
    pub cite: String,
}

/// A proposed fact (`KgwGroomFact`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct KgwGroomFact {
    /// Proposal id.
    pub id: String,
    /// The fact.
    pub statement: String,
    /// Why it was proposed.
    pub why: String,
    /// Supporting citation.
    pub cite: String,
}

/// A proposed page (`KgwGroomPage`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct KgwGroomPage {
    /// Proposal id.
    pub id: String,
    /// Page title.
    pub title: String,
    /// Page summary.
    pub summary: String,
    /// Why it was proposed.
    pub why: String,
    /// Supporting citation.
    pub cite: String,
    /// Ids of pages it links to.
    pub links: Vec<String>,
}

/// A finished groom's finds (`KgwGroomProposals`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct KgwGroomProposals {
    /// Job id.
    pub job_id: String,
    /// Target graph id.
    pub kg_id: String,
    /// Target graph name.
    pub kg_name: String,
    /// Source label.
    pub source: String,
    /// Proposed links.
    pub links: Vec<KgwGroomLink>,
    /// Proposed facts.
    pub facts: Vec<KgwGroomFact>,
    /// Proposed pages.
    pub pages: Vec<KgwGroomPage>,
    /// Finds withheld by screening.
    pub withheld: u64,
}

/// What a commit wrote (`KgwGroomCommitView`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct KgwGroomCommitView {
    /// Links written.
    pub links: u64,
    /// Facts written.
    pub facts: u64,
    /// Pages written.
    pub pages: u64,
}

impl Client {
    /// `kgwGroomStart`: start grooming. Refusals (bad input, already grooming, lockdown) come back as
    /// [`KgwGroomStarted::Error`], as in `bridge.ts`.
    ///
    /// # Errors
    ///
    /// Transport and decode errors only.
    pub async fn kgw_groom_start(&self, req: &KgwGroomStart) -> Result<KgwGroomStarted, ApiError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Started {
            job_id: String,
        }
        match self.post_reply::<Started>("/api/kgw/groom", req).await {
            Ok(s) => Ok(KgwGroomStarted::Started { job_id: s.job_id }),
            Err(ApiError::Refused(e)) => Ok(KgwGroomStarted::Error(e)),
            Err(e) => Err(e),
        }
    }

    /// `kgwGroomStatus`: a job's progress, `None` for an unknown or pruned job.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn kgw_groom_status(
        &self,
        job_id: &str,
    ) -> Result<Option<KgwGroomStatusView>, ApiError> {
        self.get_data(&format!(
            "/api/kgw/groom/status?job={}",
            encode_uri_component(job_id)
        ))
        .await
    }

    /// `kgwGroomCancel`: ask a running job to stop. `false` when it was not running, or when the reply is
    /// anything but `{ ok: true }`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn kgw_groom_cancel(&self, job_id: &str) -> Result<bool, ApiError> {
        let d: Option<serde_json::Value> = self
            .post_data("/api/kgw/groom/cancel", &json!({ "jobId": job_id }))
            .await?;
        Ok(d.is_some_and(|d| d.get("ok") == Some(&serde_json::Value::Bool(true))))
    }

    /// `kgwGroomResult`: a finished job's finds, `None` once gone (kept 24 hours).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn kgw_groom_result(
        &self,
        job_id: &str,
    ) -> Result<Option<KgwGroomProposals>, ApiError> {
        self.get_data(&format!(
            "/api/kgw/groom/result?job={}",
            encode_uri_component(job_id)
        ))
        .await
    }

    /// `kgwGroomCommit`: write the accepted proposal ids. Refusals come back as [`KgwGroomCommitted::Error`].
    ///
    /// # Errors
    ///
    /// Transport and decode errors only.
    pub async fn kgw_groom_commit(
        &self,
        job_id: &str,
        accept: &[String],
    ) -> Result<KgwGroomCommitted, ApiError> {
        match self
            .post_reply::<KgwGroomCommitView>(
                "/api/kgw/groom/commit",
                &json!({ "jobId": job_id, "accept": accept }),
            )
            .await
        {
            Ok(v) => Ok(KgwGroomCommitted::Committed(v)),
            Err(ApiError::Refused(e)) => Ok(KgwGroomCommitted::Error(e)),
            Err(e) => Err(e),
        }
    }

    /// `kgwGroomActive`: the running job, else the newest finished one with finds, else `None`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn kgw_groom_active(&self) -> Result<Option<KgwGroomStatusView>, ApiError> {
        self.get_data("/api/kgw/groom/active").await
    }
}

/// An on/off choice, sent as a JSON boolean where the engine takes one. Kept off `bool` parameters so call sites
/// read `Toggle::On`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Toggle {
    /// Off (`false`).
    Off,
    /// On (`true`).
    On,
}

impl Toggle {
    /// The wire boolean.
    #[must_use]
    pub fn is_on(self) -> bool {
        self == Self::On
    }
}

impl From<bool> for Toggle {
    fn from(on: bool) -> Self {
        if on { Self::On } else { Self::Off }
    }
}
