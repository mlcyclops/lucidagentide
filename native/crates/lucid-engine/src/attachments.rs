// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `attachments`: the files a user adds to a prompt bar, as `desktop/attachments.ts` and its routes in
//! `desktop/dev.ts` handle them. A file is copied into `~/.omp/attachments/<day>/<id>/` with its text and a record,
//! and stays only when its text could be read and the scanner let it through; everything else deletes the folder.
//! The TypeScript engine reads those folders when a message is sent.
//!
//! The text of a PDF comes from the TypeScript engine, which has the reader ([`InternalCalls::pdf_text`]). A block of
//! the scan goes to its audit. Every front door on a data folder may own the group at once: a staged folder has a new
//! random name, is made by one of them and is only ever removed whole.

use std::collections::HashMap;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use base64::Engine as _;
use base64::alphabet::STANDARD;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use lucid_attach::attach_kinds::{
    ATTACH_LIMITS, AttachExtract, attach_ext, attach_kind_of, attach_refusal, format_bytes,
};
use lucid_attach::ooxml_text::{OOXML_LIMITS, OoxmlFormat, OoxmlLimits, extract_ooxml_text};
use lucid_base::scanner_sidecar::{
    FindingType, GateDecision, GatePolicy, Limits, Scanner, scan_and_decide_large,
};
use lucid_policy::managed_config::{
    AttachPolicyView, Policy, PolicySources, attachment_retention_days, load_policy,
    managed_attachment_policy,
};
use lucid_session::util::{is_js_ws, len_utf16, slice_utf16};
use lucid_skills::kgw_assets::sanitize_attach_name;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::internal::{InternalCalls, PdfText};
use crate::local::{Asked, Local, Outcome, body_json, number};
use crate::log::log;
use crate::owner_switch::Guards;
use crate::owners::OwnerTable;
use crate::proof::{hex, random_hex};
use crate::usage::js::{iso, now_ms};

const GROUP: &str = "attachments";
const STAGE: &str = "/api/attachments";
const DISABLED: &str = "File attachments are turned off by your organization's policy.";
/// What the JSON around a file's base64 may take.
const AROUND: u64 = 64 * 1024;
const SOURCE_PATH_UNITS: usize = 1024;
const DAY_MS: i64 = 86_400_000;
const SCAN_WAIT: Duration = Duration::from_millis(8000);
/// The sweep's times, those of `scheduleAttachmentSweep`: two minutes after the start, then every six hours.
pub const SWEEP_FIRST: Duration = Duration::from_secs(120);
/// See [`SWEEP_FIRST`].
pub const SWEEP_EVERY: Duration = Duration::from_hours(6);

/// The staging of attached files.
pub struct Attachments {
    root: PathBuf,
    sources: PolicySources,
    /// Read at the first request and kept, as the TypeScript engine keeps its policy.
    policy: OnceLock<Policy>,
    scanner: Scanner,
    calls: InternalCalls,
}

impl fmt::Debug for Attachments {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Attachments").finish_non_exhaustive()
    }
}

/// Why a file was not staged.
struct Refused {
    error: String,
    blocked: bool,
}

impl<S: Into<String>> From<S> for Refused {
    fn from(error: S) -> Self {
        Self {
            error: error.into(),
            blocked: false,
        }
    }
}

/// What `meta.json` holds, in the order the TypeScript writes it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Meta<'a> {
    id: &'a str,
    name: &'a str,
    ext: &'a str,
    kind: &'a str,
    label: &'a str,
    bytes: Value,
    sha256: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_path: Option<&'a str>,
    created_at: &'a str,
    chars: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pages: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hidden_removed: Option<Value>,
}

/// A staged file as the renderer gets it (`StagedAttachment`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Staged<'a> {
    id: &'a str,
    name: &'a str,
    ext: &'a str,
    kind: &'a str,
    label: &'a str,
    bytes: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_path: Option<&'a str>,
    #[serde(rename = "stagedPath")]
    path: String,
    chars: Value,
    truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pages: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hidden_removed: Option<Value>,
}

/// A staged folder that is deleted unless it is kept.
struct Fresh<'a>(Option<&'a Path>);

impl Drop for Fresh<'_> {
    fn drop(&mut self) {
        if let Some(dir) = self.0 {
            // Best effort; the sweep deletes what is left.
            let _ = fs::remove_dir_all(dir);
        }
    }
}

/// `{ ok: false, error, data: { ok: false, error } }`.
fn refusal(error: &str) -> Outcome {
    refused(error, &json!({ "ok": false, "error": error }))
}

fn refused(error: &str, data: &Value) -> Outcome {
    Outcome::json(&json!({ "ok": false, "data": data, "error": error }))
}

/// `String.prototype.slice(0, n)`, but never half a surrogate pair.
fn cut(text: String, units: usize) -> String {
    match slice_utf16(&text, units).len() {
        end if end < text.len() => text[..end].to_owned(),
        _ => text,
    }
}

/// `/^[a-z0-9_-]{1,64}$/`.
fn is_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
}

/// `/^\d{4}-\d{2}-\d{2}$/`.
fn is_day(name: &str) -> bool {
    name.len() == 10
        && name.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}

/// A real directory, never a link or a junction.
fn real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

fn real_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

/// `parseAttachmentIds`: the strict tokens among the values, each once, in order.
fn ids_of(raw: Option<&Value>) -> Vec<&str> {
    let mut ids: Vec<&str> = Vec::new();
    for id in raw.and_then(Value::as_array).into_iter().flatten() {
        if let Some(id) = id.as_str().filter(|id| is_id(id) && !ids.contains(id)) {
            ids.push(id);
        }
    }
    ids
}

/// The name the copy is stored under: never that of a record kept beside it.
fn stored_name(name: &str) -> String {
    let lower = name.to_lowercase();
    if lower == "text.txt" || lower == "meta.json" {
        format!("file-{name}")
    } else {
        name.to_owned()
    }
}

/// The bytes of base64 as `Buffer.from` reads what `/^[A-Za-z0-9+/]*={0,2}$/` and a length that is not 1 mod 4 let
/// through, or `None` for what they do not.
fn decode(b64: &str) -> Option<Vec<u8>> {
    const LENIENT: GeneralPurpose = GeneralPurpose::new(
        &STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_allow_trailing_bits(true)
            .with_decode_padding_mode(DecodePaddingMode::RequireNone),
    );
    let core = b64.trim_end_matches('=');
    if b64.len() - core.len() > 2 || b64.len() % 4 == 1 {
        return None;
    }
    // One character that is left over holds no byte.
    let whole = if core.len() % 4 == 1 {
        core.get(..core.len() - 1)?
    } else {
        core
    };
    // A character that is left out must still be one of base64.
    if !core
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
    {
        return None;
    }
    LENIENT.decode(whole).ok()
}

/// Strict UTF-8 text without its byte-order mark, or why the bytes are no text.
fn utf8_text(data: &[u8]) -> Result<&str, &'static str> {
    if data.contains(&0) {
        return Err("it is not a text file (it holds binary data)");
    }
    let text = std::str::from_utf8(data)
        .map_err(|_| "it is not a text file LUCID can read (the bytes are not UTF-8)")?;
    // `TextDecoder` drops one mark and `utf8Text` the next.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text))
}

/// `sanitizeAttachmentText`: the text without zero-width characters and bidi controls, and how many went. Unicode tag
/// characters stay, so that the scan sees them.
fn without_hidden(mut text: String) -> (String, usize) {
    let mut removed = 0;
    text.retain(|c| {
        let hidden = matches!(
            c,
            '\u{180e}'
                | '\u{200b}'..='\u{200d}'
                | '\u{2060}'
                | '\u{feff}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
                | '\u{61c}'
        );
        removed += usize::from(hidden);
        !hidden
    });
    (text, removed)
}

/// `scanBlockWords`: what was found, in words, else the gate's reason.
fn block_words(verdict: &GateDecision) -> String {
    let mut seen: Vec<FindingType> = Vec::new();
    for finding in verdict.findings() {
        if !seen.contains(&finding.kind) {
            seen.push(finding.kind);
        }
    }
    let words: Vec<&str> = seen
        .iter()
        .filter_map(|kind| match kind {
            FindingType::UnicodeTagBlock => Some(
                "hidden Unicode tag characters, which can carry instructions a reader cannot see",
            ),
            FindingType::ZeroWidth => Some("zero-width characters"),
            FindingType::BidiControl => Some("bidi controls that reorder text"),
            FindingType::PrivateUseArea => Some("private-use characters"),
            FindingType::MixedScriptHomoglyph => {
                Some("look-alike letters from another alphabet mixed into words")
            }
            FindingType::UnicodeCategoryCf => Some("invisible formatting characters"),
            _ => None,
        })
        .collect();
    if words.is_empty() {
        verdict.reason().to_owned()
    } else {
        format!("it contains {}", words.join(" and "))
    }
}

/// The staged folder of `id` under a day folder of `root`, newest day first.
fn find_staged(root: &Path, id: &str) -> Option<PathBuf> {
    if !is_id(id) || !real_dir(root) {
        return None;
    }
    let mut days: Vec<String> = fs::read_dir(root)
        .ok()?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|day| is_day(day))
        .collect();
    days.sort_unstable_by(|a, b| b.cmp(a));
    days.iter()
        .map(|day| root.join(day))
        .filter(|day| real_dir(day))
        .map(|day| day.join(id))
        .find(|dir| real_dir(dir))
}

/// The record of a staged folder, checked field by field: the agent can write there.
fn read_meta(dir: &Path, id: &str) -> Option<Value> {
    let path = dir.join("meta.json");
    if !real_file(&path) {
        return None;
    }
    let text = fs::read(path).ok()?;
    let meta: Value =
        lucid_base::json::from_slice(String::from_utf8_lossy(&text).as_bytes()).ok()?;
    (meta.get("id").and_then(Value::as_str) == Some(id)).then_some(meta)
}

/// A whole number that is not negative.
fn whole(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(Value::as_f64)
        .filter(|n| *n >= 0.0 && n.fract() == 0.0)
}

/// One entry of `describeStaged`, `None` for an id that is missing.
fn described(root: &Path, id: &str) -> Option<Value> {
    let dir = find_staged(root, id)?;
    let meta = read_meta(&dir, id)?;
    let name = sanitize_attach_name(meta.get("name")?.as_str()?)?;
    let bytes = meta.get("bytes")?.as_f64().filter(|n| *n >= 0.0)?;
    let chars = whole(meta.get("chars"))?;
    let staged = dir.join(stored_name(&name));
    if !real_file(&staged) {
        return None;
    }
    // Kind and label come from the name, never from the record.
    let info = attach_kind_of(&name);
    let source = meta.get("sourcePath").and_then(Value::as_str);
    let source = source.map(|s| s.trim_matches(is_js_ws));
    let source = source.filter(|s| !s.is_empty());
    serde_json::to_value(Staged {
        id,
        name: &name,
        ext: &attach_ext(&name),
        kind: info.kind.as_str(),
        label: &info.label,
        bytes: number(bytes),
        source_path: source.map(|s| slice_utf16(s, SOURCE_PATH_UNITS)),
        path: staged.to_string_lossy().into_owned(),
        chars: number(chars),
        truncated: chars > f64::from(ATTACH_LIMITS.prompt_chars_per_file),
        pages: whole(meta.get("pages")).map(number),
        hidden_removed: whole(meta.get("hiddenRemoved"))
            .filter(|n| *n > 0.0)
            .map(number),
    })
    .ok()
}

/// Makes the new folder `dir` under the day folder `day`, both real folders under `root`.
fn make_folder(root: &Path, day: &Path, dir: &Path) -> Result<(), Refused> {
    let failed =
        |e: io::Error| Refused::from(cut(format!("The file could not be staged: {e}"), 400));
    // A sweep can delete an empty day folder between the two steps.
    let mut tries = 3;
    loop {
        fs::create_dir_all(day).map_err(failed)?;
        if !real_dir(root) || !real_dir(day) {
            return Err("The attachments folder is a link, so nothing was written to it.".into());
        }
        tries -= 1;
        match fs::create_dir(dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound && tries > 0 => {}
            made => return made.map_err(failed),
        }
    }
}

/// Writes a file of a fresh folder. Nothing that is there already is written through.
fn write_new(path: &Path, data: &[u8]) -> io::Result<()> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?
        .write_all(data)
}

impl Attachments {
    /// The files lie under `home`. `folder`, the TypeScript engine's, and `env` decide which scanner is started.
    #[must_use]
    pub fn new(
        home: &Path,
        folder: &Path,
        env: HashMap<String, String>,
        sources: PolicySources,
        calls: InternalCalls,
    ) -> Self {
        let limits = Limits {
            timeout: SCAN_WAIT,
            ..Limits::default()
        };
        Self {
            root: home.join(".omp").join("attachments"),
            sources,
            policy: OnceLock::new(),
            scanner: Scanner::new(env, folder.to_string_lossy(), limits),
            calls,
        }
    }

    fn policy(&self) -> &Policy {
        self.policy
            .get_or_init(|| load_policy(&self.sources).policy)
    }

    fn view(&self) -> AttachPolicyView {
        managed_attachment_policy(self.policy().config())
    }

    /// `POST /api/attachments`.
    fn upload(&self, body: &[u8]) -> Outcome {
        let policy = self.view();
        if !policy.enabled {
            return refusal(DISABLED);
        }
        let text = String::from_utf8_lossy(body);
        let Ok(body) = lucid_base::json::from_slice::<Value>(text.as_bytes()) else {
            return refusal("That request was not JSON.");
        };
        let text = |name: &str| body.get(name).and_then(Value::as_str);
        let name = text("name").unwrap_or_default();
        let mut b64 = text("dataBase64").unwrap_or_default();
        if b64.starts_with("data:") {
            b64 = b64.split_once(',').map_or(b64, |(_, data)| data);
        }
        if name.is_empty() {
            return refusal("Send { name, dataBase64 }.");
        }
        let max = usize::try_from(policy.bytes.div_ceil(3) * 4).unwrap_or(usize::MAX);
        if len_utf16(b64) > max.saturating_add(4) {
            let mb = (policy.bytes + 512 * 1024) / (1024 * 1024);
            let error = format!("That file is over the {mb} MB limit for one file.");
            return refusal(&error);
        }
        let Some(data) = decode(b64) else {
            return refusal("That file's data was not valid base64.");
        };
        match self.stage(name, &data, text("sourcePath"), &policy) {
            Ok(attachment) => Outcome::json(
                &json!({ "ok": true, "data": { "ok": true, "attachment": attachment } }),
            ),
            Err(Refused {
                error,
                blocked: true,
            }) => refused(
                &error,
                &json!({ "ok": false, "error": error, "blocked": true }),
            ),
            Err(Refused { error, .. }) => refusal(&error),
        }
    }

    /// `stageAttachment`: copies, reads, scans and records one file. Every refusal after the folder exists deletes it.
    fn stage(
        &self,
        raw_name: &str,
        data: &[u8],
        source_path: Option<&str>,
        policy: &AttachPolicyView,
    ) -> Result<Value, Refused> {
        let name = sanitize_attach_name(raw_name).ok_or("That file has no usable name.")?;
        if let Some(why) = attach_refusal(&name) {
            return Err(format!("{name}: {why}").into());
        }
        let bytes = u64::try_from(data.len()).unwrap_or(u64::MAX);
        #[expect(
            clippy::as_conversions,
            clippy::cast_precision_loss,
            reason = "sizes far below 2^53"
        )]
        let (size, most) = (bytes as f64, policy.bytes as f64);
        if bytes > policy.bytes {
            let (size, most) = (format_bytes(size), format_bytes(most));
            return Err(format!("{name} is {size}, over the {most} limit for one file.").into());
        }
        let info = attach_kind_of(&name);
        let ext = attach_ext(&name);
        let now = iso(now_ms());
        let random = random_hex::<9>().map_err(|e| format!("The file could not be staged: {e}"))?;
        let id = format!("att-{random}");
        let day = self.root.join(now.get(..10).unwrap_or_default());
        let dir = day.join(&id);
        let source = source_path.map(|s| s.trim_matches(is_js_ws));
        let source = source
            .filter(|s| !s.is_empty())
            .map(|s| slice_utf16(s, SOURCE_PATH_UNITS));

        make_folder(&self.root, &day, &dir)?;
        let mut fresh = Fresh(Some(&dir));
        let failed =
            |e: io::Error| Refused::from(cut(format!("The file could not be staged: {e}"), 400));
        let staged = dir.join(stored_name(&name));
        write_new(&staged, data).map_err(failed)?;

        let (text, pages) = self.read_text(&name, info.extract, data)?;
        let limit = usize::try_from(ATTACH_LIMITS.extract_chars).unwrap_or(usize::MAX);
        if len_utf16(&text) > limit {
            return Err(too_long(&name));
        }
        let (text, removed) = without_hidden(text);
        // The name is scanned with the text: the model is shown it.
        let verdict = scan_and_decide_large(
            &self.scanner,
            &format!("{name}\n{text}"),
            &GatePolicy::default(),
        );
        if verdict.block() {
            self.audit(&name, verdict.reason());
            let why = block_words(&verdict);
            let error = format!("{name} was blocked by the security scan: {why}.");
            return Err(Refused {
                error: cut(error, 400),
                blocked: true,
            });
        }

        let chars = len_utf16(&text);
        let pages = pages.map(Value::from);
        let hidden = (removed > 0).then(|| Value::from(removed));
        let meta = Meta {
            id: &id,
            name: &name,
            ext: &ext,
            kind: info.kind.as_str(),
            label: &info.label,
            bytes: bytes.into(),
            sha256: &hex(&Sha256::digest(data)),
            source_path: source,
            created_at: &now,
            chars,
            pages: pages.clone(),
            hidden_removed: hidden.clone(),
        };
        let meta = serde_json::to_vec_pretty(&meta).map_err(|e| failed(e.into()))?;
        write_new(&dir.join("text.txt"), text.as_bytes()).map_err(failed)?;
        write_new(&dir.join("meta.json"), &meta).map_err(failed)?;
        let attachment = serde_json::to_value(Staged {
            id: &id,
            name: &name,
            ext: &ext,
            kind: info.kind.as_str(),
            label: &info.label,
            bytes: bytes.into(),
            source_path: source,
            path: staged.to_string_lossy().into_owned(),
            chars: chars.into(),
            truncated: chars
                > usize::try_from(ATTACH_LIMITS.prompt_chars_per_file).unwrap_or(usize::MAX),
            pages,
            hidden_removed: hidden,
        })
        .map_err(|e| failed(e.into()))?;
        fresh.0 = None;
        Ok(attachment)
    }

    /// The text of a file by its kind, and the pages of a PDF. An unreadable file is never an empty one.
    fn read_text(
        &self,
        name: &str,
        extract: AttachExtract,
        data: &[u8],
    ) -> Result<(String, Option<u64>), Refused> {
        let unread = |why: &dyn fmt::Display| {
            let error = format!("{name} was not added: its text could not be read ({why}).");
            Refused::from(cut(error, 400))
        };
        let format = match extract {
            AttachExtract::Image => return Ok((String::new(), None)),
            AttachExtract::Utf8 => {
                return match utf8_text(data) {
                    Ok(text) => Ok((text.to_owned(), None)),
                    Err(why) => Err(format!("{name} was not added: {why}.").into()),
                };
            }
            AttachExtract::Pdf => {
                return match Handle::current().block_on(self.calls.pdf_text(data)) {
                    Ok(PdfText::Text { text, pages }) => Ok((text, Some(pages))),
                    Ok(PdfText::Over { .. }) => Err(too_long(name)),
                    Ok(PdfText::Unreadable { error }) => Err(unread(&error)),
                    Err(e) => Err(unread(&e)),
                };
            }
            AttachExtract::Docx => OoxmlFormat::Docx,
            AttachExtract::Xlsx => OoxmlFormat::Xlsx,
            AttachExtract::Pptx => OoxmlFormat::Pptx,
        };
        let limits = OoxmlLimits {
            max_chars: usize::try_from(ATTACH_LIMITS.extract_chars).unwrap_or(usize::MAX),
            ..OOXML_LIMITS
        };
        match extract_ooxml_text(format, data, &limits) {
            Ok(read) => Ok((read.text, None)),
            Err(e) => Err(unread(&e)),
        }
    }

    /// Puts a block of the scan into the audit of the TypeScript engine. The block stands whatever becomes of it.
    fn audit(&self, name: &str, reason: &str) {
        let reason = cut(format!("{name}: {reason}"), 200);
        if let Err(e) =
            Handle::current().block_on(self.calls.record_scan_refusal("attachment", &reason))
        {
            log(format_args!(
                "a blocked attachment is not in the audit: {e}"
            ));
        }
    }

    /// `POST /api/attachments/remove`.
    fn remove(&self, body: &[u8]) -> Result<Outcome, Outcome> {
        let body = body_json(body)?;
        if body.is_null() {
            return Err(Outcome::failed(&"the body is null"));
        }
        let dir = body
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| find_staged(&self.root, id));
        let removed = dir.is_some_and(|dir| {
            fs::remove_dir_all(dir).map_or_else(|e| e.kind() == io::ErrorKind::NotFound, |()| true)
        });
        Ok(Outcome::data(&json!({ "removed": removed })))
    }

    /// `POST /api/attachments/describe`: the staged files that still exist, and the ids that do not.
    fn describe(&self, body: &[u8]) -> Result<Outcome, Outcome> {
        if !self.view().enabled {
            return Ok(refusal(DISABLED));
        }
        let body = body_json(body)?;
        if body.is_null() {
            return Err(Outcome::failed(&"the body is null"));
        }
        let (mut attachments, mut missing) = (Vec::new(), Vec::new());
        for id in ids_of(body.get("ids")).into_iter().take(100) {
            match described(&self.root, id) {
                Some(attachment) => attachments.push(attachment),
                None => missing.push(id),
            }
        }
        Ok(Outcome::data(
            &json!({ "ok": true, "attachments": attachments, "missing": missing }),
        ))
    }

    /// `sweepAttachments`: deletes the staged folders older than `days` at `now`, then the empty day folders, and
    /// gives how many it deleted. Only real folders named like ours; a link is never followed.
    pub fn sweep(&self, now: i64, days: u32) -> usize {
        let mut removed = 0;
        if !real_dir(&self.root) {
            return removed;
        }
        let cutoff = now - i64::from(days.max(1)) * DAY_MS;
        let Ok(entries) = fs::read_dir(&self.root) else {
            return removed;
        };
        for day in entries.filter_map(Result::ok) {
            if !day.file_name().to_str().is_some_and(is_day) || !real_dir(&day.path()) {
                continue;
            }
            let Ok(ids) = fs::read_dir(day.path()) else {
                continue;
            };
            let mut left = 0;
            for entry in ids {
                let Ok(entry) = entry else {
                    left += 1;
                    continue;
                };
                let dir = entry.path();
                if entry.file_name().to_str().is_some_and(is_id)
                    && real_dir(&dir)
                    && created(&dir).is_some_and(|at| at < cutoff)
                    && fs::remove_dir_all(&dir).is_ok()
                {
                    removed += 1;
                } else {
                    left += 1;
                }
            }
            if left == 0 {
                // Not empty after all: the next sweep.
                let _ = fs::remove_dir(day.path());
            }
        }
        removed
    }

    /// Sweeps `first` after the start and then `every` so often, each time only when `served` gives this program the
    /// group then, and never while its owner changes. A policy that cannot be used deletes nothing.
    pub async fn sweep_when_owned(
        self: Arc<Self>,
        served: watch::Receiver<OwnerTable>,
        guards: Guards,
        first: Duration,
        every: Duration,
    ) {
        let mut wait = first;
        loop {
            tokio::time::sleep(wait).await;
            wait = every;
            let Some(at_work) = guards.take(&served, GROUP, Duration::MAX).await else {
                continue;
            };
            let this = Arc::clone(&self);
            let swept = tokio::task::spawn_blocking(move || {
                let _at_work = at_work;
                if let Some(days) = attachment_retention_days(this.policy()) {
                    this.sweep(now_ms(), days);
                }
            });
            if let Err(e) = swept.await {
                log(format_args!("the retention sweep failed: {e}"));
            }
        }
    }
}

/// When a staged folder was made: its record's `createdAt`, else the folder's own time, in milliseconds.
fn created(dir: &Path) -> Option<i64> {
    let record = dir.join("meta.json");
    let named = real_file(&record)
        .then(|| fs::read(record).ok())
        .flatten()
        .and_then(|text| {
            let text = String::from_utf8_lossy(&text);
            let meta: Value = lucid_base::json::from_slice(text.as_bytes()).ok()?;
            let at: jiff::Timestamp = meta.get("createdAt")?.as_str()?.parse().ok()?;
            Some(at.as_millisecond())
        });
    named.or_else(|| {
        let at = fs::symlink_metadata(dir).ok()?.modified().ok()?;
        let at = at.duration_since(std::time::UNIX_EPOCH).ok()?;
        i64::try_from(at.as_millis()).ok()
    })
}

fn too_long(name: &str) -> Refused {
    format!("{name} was not added: it holds more than 4,000,000 characters of text.").into()
}

impl Local for Attachments {
    fn group(&self) -> &'static str {
        GROUP
    }

    /// Checked before anything is decoded, as `readJsonCapped` does for an upload. Turned off, neither route that
    /// takes files reads a body.
    fn body_max(&self, asked: &Asked<'_>) -> Option<(u64, Outcome)> {
        if asked.method != "POST" || !matches!(asked.path, STAGE | "/api/attachments/describe") {
            return None;
        }
        let policy = self.view();
        if !policy.enabled {
            return Some((0, refusal(DISABLED)));
        }
        (asked.path == STAGE).then(|| {
            let max = policy.bytes.div_ceil(3) * 4 + AROUND;
            let limit = if max >= 1024 * 1024 {
                format!("{} MB", (max + 512 * 1024) / (1024 * 1024))
            } else {
                format!("{} KB", (max + 512) / 1024)
            };
            let error = format!("That request is over the {limit} limit.");
            (max, refusal(&error))
        })
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        match (asked.method, asked.path) {
            ("GET", "/api/attachments/policy") => {
                let policy = self.view();
                Outcome::data(&json!({
                    "enabled": policy.enabled,
                    "files": policy.files,
                    "bytes": policy.bytes,
                    "retentionDays": policy.retention_days,
                }))
            }
            ("POST", STAGE) => self.upload(body),
            ("POST", "/api/attachments/remove") => {
                self.remove(body).unwrap_or_else(|refused| refused)
            }
            ("POST", "/api/attachments/describe") => {
                self.describe(body).unwrap_or_else(|refused| refused)
            }
            _ => Outcome::error(hyper::StatusCode::NOT_FOUND, "not found"),
        }
    }
}
