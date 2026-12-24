// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Backing the vault up to a company's own secrets manager, and pulling it back (port of
//! `desktop/vault_destinations.ts`, P-VAULT-DEST.1, ADR-0478, Contract C).
//!
//! This module never talks to a cloud. It keeps the destinations, which hold no secret, in the settings, and
//! hands each request to the enterprise add-on's `kms` connector as a file:
//!
//! - in a new folder only the user can read ([`create_user_only_dir`]), made for that one call;
//! - with at most [`PUSH_BATCH_SIZE`] secrets;
//! - overwritten and removed when the call ends, however it ends. What a stopped engine leaves is removed at
//!   the next start ([`crate::vault_lifecycle`]).
//!
//! The values of a pull come back in one more file in that folder. No value is in a result, an error or a log
//! line: every text the connector returns is cleaned of every value the call involved.
//!
//! Without the add-on every call to a destination is refused with the add-on's own note.
//!
//! A destination with `autoBackup` gets each secret stored or changed through the vault store a quarter of a
//! second later, a burst of them as one push.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use lucid_base::addon_seam::{
    ConnectorReply, ConnectorStatus, connector_status, connector_version, run_connector_reply,
};
use lucid_policy::incident_report::to_iso_string;
use lucid_session::subagent_activity::date_parse;
use lucid_vault::engine_vault::{
    VaultEntry, VaultEntryMeta, VaultKind, VaultMetaPatch, VaultSource, is_env_name,
};
use lucid_vault::env_name_policy::may_hold_global_env;
use lucid_vault::files::{create_new_private, open_no_follow, read_open};
use lucid_vault::secret_fallback::{
    DirOptions, FallbackRefused, HostEnv, create_user_only_dir, wipe_and_delete,
};
use lucid_vault::vault_store::{
    ImportCounts, ImportEntry, ListenerId, VaultStore, compare_refs, is_vault_ref,
};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::vault_env::VaultEnv;

/// The kinds of destination.
pub const DESTINATION_KINDS: [&str; 4] = ["azure-kv", "aws-sm", "gcp-sm", "hashicorp-vault"];
/// How the folder of a request is named.
pub const REQUEST_DIR_PREFIX: &str = "lucid-vdest-";
/// At most this many secrets are in one request.
pub const PUSH_BATCH_SIZE: usize = 25;
const MAX_DESTINATIONS: usize = 20;
/// The answer to a pull: no larger than a vault can be.
const MAX_PULLED: u64 = 64 * 1024 * 1024;
const BACKUP_DELAY: Duration = Duration::from_millis(250);

/// Why a call was refused, with the HTTP status its route answers. Never holds a value.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DestinationError {
    /// What to tell the user.
    pub message: String,
    /// 400 for bad input, 404 for an unknown destination, 409 without the add-on, 500 when the vault, the
    /// settings or the private folder fail.
    pub status: u16,
}

impl DestinationError {
    fn new(status: u16, message: impl Into<String>) -> Self {
        DestinationError {
            message: message.into(),
            status,
        }
    }
}

impl fmt::Display for DestinationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DestinationError {}

type Outcome<T> = Result<T, DestinationError>;

/// The settings' `vaultDestinations`, as the JSON it is: what another build wrote into an entry stays.
pub trait DestinationSettings: Send + Sync {
    /// The stored list; empty when there is none.
    ///
    /// # Errors
    /// The settings cannot be read.
    fn load(&self) -> io::Result<Vec<Value>>;
    /// Stores what `change` makes of the list it is now. An empty list removes the setting.
    ///
    /// # Errors
    /// The settings cannot be read or written.
    fn update(&self, change: &mut dyn FnMut(&mut Vec<Value>)) -> io::Result<()>;
}

/// The add-on's `kms` connector.
pub trait KmsConnector: Send + Sync {
    /// Whether it is installed.
    fn status(&self) -> ConnectorStatus;
    /// Its version.
    fn version(&self) -> Option<String>;
    /// Runs `verb` on a request file.
    fn run(&self, verb: &str, request: &Path, timeout: Duration) -> ConnectorReply;
}

/// The connector of the add-on beside this installation.
#[derive(Debug, Clone, Copy, Default)]
#[expect(clippy::exhaustive_structs, reason = "it has nothing to hold")]
pub struct AddonConnector;

impl KmsConnector for AddonConnector {
    fn status(&self) -> ConnectorStatus {
        connector_status("kms")
    }
    fn version(&self) -> Option<String> {
        connector_version("kms")
    }
    fn run(&self, verb: &str, request: &Path, timeout: Duration) -> ConnectorReply {
        run_connector_reply("kms", verb, &request.to_string_lossy(), timeout)
    }
}

// ---- names ----

/// JS `s.slice(0, n)`, whole characters only.
fn head(s: &str, n: usize) -> &str {
    let mut units = 0;
    let end = s.char_indices().find_map(|(i, c)| {
        units += c.len_utf16();
        (units > n).then_some(i)
    });
    end.and_then(|i| s.get(..i)).unwrap_or(s)
}

fn units(s: &str) -> usize {
    s.encode_utf16().count()
}

/// The name a vault entry has at a destination: `lucid-` and the ref, each character that is no ASCII letter,
/// digit or `-` as `-`, at most 127. The connector derives the same name.
///
/// # Errors
/// The ref has no letter or digit.
pub fn azure_secret_name(reference: &str) -> Result<String, String> {
    if !reference.contains(|c: char| c.is_ascii_alphanumeric()) {
        return Err(format!(
            "vault ref \"{}\" does not map to a Key Vault secret name (no letters or digits left after mapping)",
            head(reference, 80)
        ));
    }
    let mut name = String::from("lucid-");
    for c in reference.chars() {
        if c.is_ascii_alphanumeric() {
            name.push(c);
        } else {
            name.extend(std::iter::repeat_n('-', c.len_utf16()));
        }
    }
    name.truncate(127);
    Ok(name)
}

/// The tags of a secret at a destination.
pub fn lucid_secret_tags(reference: &str, kind: &str, added_at: f64) -> Value {
    json!({
        "lucid-ref": reference,
        "lucid-kind": kind,
        "lucid-added": to_iso_string(added_at).unwrap_or_default(),
    })
}

// ---- what a destination may be ----

/// What a caller saves, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DestinationInput {
    /// The one to change; `None` makes a new one.
    pub id: Option<String>,
    /// Shown to the user.
    pub name: String,
    /// One of [`DESTINATION_KINDS`].
    pub kind: String,
    /// Where it is and how to sign in. Holds no secret, at most refs to one.
    pub config: BTreeMap<String, String>,
    /// Back up each new secret.
    pub auto_backup: bool,
}

fn is_id(s: &str) -> bool {
    (1..=40).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// 3 to 24 letters, digits and single hyphens, a letter first and no hyphen last.
fn is_azure_vault(s: &str) -> bool {
    (3..=24).contains(&s.len())
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && s.starts_with(|c: char| c.is_ascii_alphabetic())
        && !s.ends_with('-')
        && !s.contains("--")
}

/// A GUID or a domain.
fn is_azure_id(s: &str) -> bool {
    s.len() <= 100
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

fn azure_problems(config: &BTreeMap<String, String>, refs: &BTreeSet<String>) -> Vec<String> {
    const FIELDS: [&str; 6] = [
        "vaultName",
        "cloud",
        "auth",
        "tenantId",
        "clientId",
        "clientSecretRef",
    ];
    let mut problems: Vec<String> = config
        .keys()
        .filter(|k| !FIELDS.contains(&k.as_str()))
        .map(|k| format!("unknown azure-kv config field \"{}\"", head(k, 40)))
        .collect();
    let mut need = |ok: bool, why: &str| {
        if !ok {
            problems.push(why.to_owned());
        }
    };
    let field = |k: &str| config.get(k).map(String::as_str);
    let one_of = |k: &str, all: &[&str]| field(k).is_some_and(|v| all.contains(&v));
    need(
        field("vaultName").is_some_and(is_azure_vault),
        "vaultName must be a Key Vault name (3-24 letters, digits or single hyphens, starting with a letter)",
    );
    need(
        one_of("cloud", &["public", "usgov"]),
        "cloud must be \"public\" or \"usgov\"",
    );
    need(
        one_of("auth", &["azure-cli", "managed-identity", "client-secret"]),
        "auth must be \"azure-cli\", \"managed-identity\" or \"client-secret\"",
    );
    need(
        field("tenantId").is_none_or(is_azure_id),
        "tenantId is not a tenant id or domain",
    );
    need(
        field("clientId").is_none_or(is_azure_id),
        "clientId is not a client id",
    );
    if field("auth") == Some("client-secret") {
        need(
            field("tenantId").is_some(),
            "client-secret auth needs tenantId",
        );
        need(
            field("clientId").is_some(),
            "client-secret auth needs clientId",
        );
        need(
            field("clientSecretRef").is_some(),
            "client-secret auth needs clientSecretRef (pick the vault entry holding the client secret)",
        );
    }
    need(
        field("clientSecretRef").is_none_or(|r| is_vault_ref(r) && refs.contains(r)),
        "clientSecretRef must name an entry in the vault",
    );
    problems
}

fn generic_problems(config: &BTreeMap<String, String>, refs: &BTreeSet<String>) -> Vec<String> {
    const SECRET_WORDS: [&str; 8] = [
        "secret",
        "passw",
        "token",
        "apikey",
        "api_key",
        "credential",
        "privatekey",
        "private_key",
    ];
    let mut problems = Vec::new();
    if config.len() > 12 {
        problems.push("at most 12 config fields".to_owned());
    }
    for (k, v) in config {
        let plain = k.len() <= 40
            && k.starts_with(|c: char| c.is_ascii_alphabetic())
            && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        let lower = k.to_ascii_lowercase();
        if !plain {
            problems.push(format!(
                "config field \"{}\" is not a plain name",
                head(k, 40)
            ));
        } else if k.ends_with("Ref") {
            if !is_vault_ref(v) || !refs.contains(v) {
                problems.push(format!("{k} must name an entry in the vault"));
            }
        } else if SECRET_WORDS.iter().any(|w| lower.contains(w)) {
            problems.push(format!(
                "config field \"{k}\" looks like a secret: store the secret in the vault and name it with a \"{k}Ref\" field"
            ));
        }
    }
    problems
}

/// Checks and cleans what a caller wants to save. `refs` are the entries of the vault.
///
/// # Errors
/// Status 400, naming every problem; never a value.
pub fn validate_destination_input(
    input: &Value,
    refs: &BTreeSet<String>,
) -> Outcome<DestinationInput> {
    let mut problems = Vec::new();
    let text = |k: &str| input[k].as_str().unwrap_or_default();
    let name = js_trim(text("name"));
    if name.is_empty() || units(name) > 80 {
        problems.push("a name of 1-80 characters is required".to_owned());
    }
    let kind = text("kind");
    let known = DESTINATION_KINDS.contains(&kind);
    if !known {
        problems.push(format!(
            "kind must be one of {}",
            DESTINATION_KINDS.join(", ")
        ));
    }
    let id = Some(text("id")).filter(|id| !id.is_empty());
    if id.is_some_and(|id| !is_id(id)) {
        problems.push("invalid destination id".to_owned());
    }
    let mut config = BTreeMap::new();
    if let Some(given) = input["config"].as_object() {
        for (k, v) in given {
            let Some(v) = v.as_str().map(js_trim) else {
                problems.push(format!("config field \"{}\" must be text", head(k, 40)));
                continue;
            };
            if units(v) > 300 {
                problems.push(format!(
                    "config field \"{}\" is longer than 300 characters",
                    head(k, 40)
                ));
            } else if !v.is_empty() {
                config.insert(k.clone(), v.to_owned());
            }
        }
        if known {
            problems.extend(if kind == "azure-kv" {
                azure_problems(&config, refs)
            } else {
                generic_problems(&config, refs)
            });
        }
    } else {
        problems.push("config is required".to_owned());
    }
    if !problems.is_empty() {
        let why = format!("invalid destination: {}", problems.join("; "));
        return Err(DestinationError::new(400, why));
    }
    Ok(DestinationInput {
        id: id.map(str::to_owned),
        name: name.to_owned(),
        kind: kind.to_owned(),
        config,
        auto_backup: input["autoBackup"] == true,
    })
}

/// JS `trim`.
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}')
}

// ---- results ----

/// The answer of [`Destinations::check`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct CheckResult {
    /// The sign-in works and the destination answers.
    pub ok: bool,
    /// What the connector said.
    pub detail: String,
}

/// One secret the destination holds now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Pushed {
    /// The vault entry.
    #[serde(rename = "ref")]
    pub reference: String,
    /// Its name there.
    pub name: String,
    /// The version it got.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// One entry that was not sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct NotPushed {
    /// The vault entry.
    #[serde(rename = "ref")]
    pub reference: String,
    /// Why.
    pub reason: String,
}

/// The answer of [`Destinations::push`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct PushResult {
    /// Everything that was sent arrived.
    pub ok: bool,
    /// What arrived.
    pub pushed: Vec<Pushed>,
    /// What was not sent.
    pub skipped: Vec<NotPushed>,
    /// What the connector said.
    pub detail: String,
}

/// How the copy in this vault compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum LocalCopy {
    /// This vault has none.
    Missing,
    /// It is older than the one at the destination.
    Older,
    /// It is as new or newer, or the destination gives no date.
    Current,
}

/// One LUCID secret at a destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RemoteItem {
    /// Its name there.
    pub name: String,
    /// The vault entry it is a copy of.
    #[serde(rename = "ref")]
    pub reference: String,
    /// What it holds, by its tag.
    pub kind: Option<&'static str>,
    /// When it changed there.
    pub updated_on: Option<String>,
    /// The copy here.
    pub local: LocalCopy,
}

/// The answer of [`Destinations::list`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ListResult {
    /// The destination answered.
    pub ok: bool,
    /// The secrets LUCID wrote.
    pub items: Vec<RemoteItem>,
    /// How many others there are.
    pub unmapped: usize,
    /// What the connector said.
    pub detail: String,
}

/// The answer of [`Destinations::pull`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct PullResult {
    /// All that was asked for came, and the vault took it.
    pub ok: bool,
    /// Entries this vault did not have.
    pub added: usize,
    /// Entries that were older here.
    pub updated: usize,
    /// Entries with the same value.
    pub unchanged: usize,
    /// Entries that had become newer here meanwhile.
    pub skipped: usize,
    /// The entries handed to the vault.
    pub refs: Vec<String>,
    /// What happened.
    pub detail: String,
}

/// How the last automatic backup to a destination went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct BackupStatus {
    /// Epoch ms.
    pub at: u64,
    /// It worked.
    pub ok: bool,
    /// How many secrets arrived.
    pub pushed: usize,
    /// What happened.
    pub detail: String,
}

// ---- cleaning ----

/// The forms in which a value may stand in a text: as it is, inside JSON, and in base64.
fn forms(value: &str) -> impl Iterator<Item = String> {
    let quoted = Value::from(value).to_string();
    let escaped = quoted[1..quoted.len() - 1].to_owned();
    let b64 = base64::engine::general_purpose::STANDARD.encode(value);
    let open = b64.trim_end_matches('=').to_owned();
    let url = open.replace('+', "-").replace('/', "_");
    [value.to_owned(), escaped, b64, url, open].into_iter()
}

/// How `text` begins with `form` as an address or a web form spells it: any sign as it is or as `%XX`, a
/// blank also as `+`. Its length there; `Err` with how many bytes of `form` were read when the text ended.
fn spelled(form: &[u8], text: &[u8]) -> Option<Result<usize, usize>> {
    let digit = |b: u8| char::from(b).to_digit(16);
    let mut rest = text;
    for (read, b) in form.iter().enumerate() {
        rest = match rest {
            [] => return Some(Err(read)),
            [b'%', high, low, after @ ..]
                if digit(*high) == Some(u32::from(b >> 4))
                    && digit(*low) == Some(u32::from(b & 15)) =>
            {
                after
            }
            [b'%'] => return Some(Err(read)),
            [b'%', high] if digit(*high) == Some(u32::from(b >> 4)) => return Some(Err(read)),
            [c, after @ ..] if c == b || (*b == b' ' && *c == b'+') => after,
            _ => return None,
        };
    }
    Some(Ok(text.len() - rest.len()))
}

/// `text` without `form` as [`spelled`] finds it, also where the text was cut off inside it.
fn without_spelled(text: &str, form: &str, gone: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(next) = rest.chars().next() {
        match spelled(form.as_bytes(), rest.as_bytes()) {
            Some(Ok(len)) => {
                out.push_str(gone);
                rest = rest.get(len..).unwrap_or_default();
            }
            Some(Err(read)) if read >= 4 => {
                out.push_str(gone);
                rest = "";
            }
            _ => {
                out.push(next);
                rest = rest.get(next.len_utf8()..).unwrap_or_default();
            }
        }
    }
    out
}

/// `text` without the `secrets` of four characters and more, in any of the forms a program may print them,
/// each also as it stands in an address or a web form, and also when the end of the text was cut off inside
/// one.
pub fn scrub_values<S: AsRef<str>>(text: &str, secrets: &[S]) -> String {
    const GONE: &str = "[redacted]";
    let mut all: Vec<String> = secrets
        .iter()
        .map(AsRef::as_ref)
        .filter(|s| units(s) >= 4)
        .flat_map(forms)
        .filter(|f| units(f) >= 4)
        .collect();
    // The longest first: one value may be a part of another.
    all.sort_by_key(|f| std::cmp::Reverse(f.len()));
    all.dedup();
    let mut out = text.to_owned();
    for form in &all {
        if out.contains(form.as_str()) {
            out = out.replace(form.as_str(), GONE);
        }
        if out.contains(['%', '+']) {
            out = without_spelled(&out, form, GONE);
        }
    }
    let cut = all
        .iter()
        .filter_map(|form| {
            let starts = form.char_indices().skip(4).map(|(i, _)| i);
            starts.filter(|i| out.ends_with(&form[..*i])).max()
        })
        .max();
    if let Some(len) = cut {
        out.truncate(out.len() - len);
        out.push_str(GONE);
    }
    out
}

// ---- the request's folder ----

/// The folder of one request; dropping it overwrites the files in it and removes it.
struct RequestDir(PathBuf);

impl Drop for RequestDir {
    fn drop(&mut self) {
        for file in fs::read_dir(&self.0).into_iter().flatten().flatten() {
            // Removed below regardless.
            let _ = wipe_and_delete(&file.path());
        }
        for _ in 0..2 {
            match fs::remove_dir_all(&self.0) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => {}
                _ => return,
            }
        }
        crate::note(format_args!(
            "[vault-dest] could not remove the request folder {}; delete it by hand",
            self.0.display()
        ));
    }
}

type MakeDir = Box<dyn Fn(&str) -> Result<PathBuf, FallbackRefused> + Send + Sync>;

#[derive(Default)]
struct Backup {
    /// Entries to push, in the order they were stored.
    pending: Vec<String>,
    /// A thread waits for the burst to end, or pushes.
    running: bool,
    /// Push now.
    hurry: bool,
    last: HashMap<String, BackupStatus>,
}

struct Inner {
    store: Arc<VaultStore>,
    env: Arc<VaultEnv>,
    settings: Arc<dyn DestinationSettings>,
    connector: Arc<dyn KmsConnector>,
    make_dir: MakeDir,
    backup: Mutex<Backup>,
    changed: Condvar,
}

/// The vault destinations. Methods block: on the connector, which talks to a cloud, for minutes.
pub struct Destinations {
    inner: Arc<Inner>,
    listener: ListenerId,
}

impl fmt::Debug for Destinations {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Destinations").finish_non_exhaustive()
    }
}

impl Drop for Destinations {
    fn drop(&mut self) {
        self.inner.store.remove_listener(self.listener);
    }
}

/// What to put into a request, and what to clean every answer of.
struct Target {
    destination: Value,
    secrets: Vec<String>,
}

/// One secret to send.
struct Item {
    name: String,
    entry: VaultEntry,
}

struct Answer {
    reply: ConnectorReply,
    /// The values of a pull, by name.
    values: Option<BTreeMap<String, String>>,
}

impl Destinations {
    /// Starts to listen for secrets to back up.
    pub fn new(
        store: Arc<VaultStore>,
        env: Arc<VaultEnv>,
        settings: Arc<dyn DestinationSettings>,
        connector: Arc<dyn KmsConnector>,
        host: HostEnv,
    ) -> Destinations {
        let options = DirOptions::new(host);
        let host = options.host;
        Self::with_dirs(
            store,
            env,
            settings,
            connector,
            Box::new(move |prefix| create_user_only_dir(prefix, &DirOptions::new(host.clone()))),
        )
    }

    /// [`Destinations::new`] with the maker of the request folders (a test refuses one).
    #[doc(hidden)]
    pub fn with_dirs(
        store: Arc<VaultStore>,
        env: Arc<VaultEnv>,
        settings: Arc<dyn DestinationSettings>,
        connector: Arc<dyn KmsConnector>,
        make_dir: MakeDir,
    ) -> Destinations {
        let inner = Arc::new(Inner {
            store,
            env,
            settings,
            connector,
            make_dir,
            backup: Mutex::default(),
            changed: Condvar::new(),
        });
        let weak: Weak<Inner> = Arc::downgrade(&inner);
        let listener = inner.store.on_write(move |meta| {
            if let Some(inner) = weak.upgrade() {
                Inner::queue_backup(&inner, &meta.reference);
            }
        });
        Destinations { inner, listener }
    }

    /// The stored destinations. They hold no secret.
    ///
    /// # Errors
    /// The settings cannot be read.
    pub fn stored(&self) -> Outcome<Vec<Value>> {
        self.inner.stored()
    }

    /// Checks `input` and adds it, or changes the one with its id, whose first date stays.
    ///
    /// # Errors
    /// 400 for bad input, 500 when the settings fail.
    pub fn save(&self, input: &Value) -> Outcome<Value> {
        let refs = self.inner.store.list();
        let refs = refs.into_iter().map(|m| m.reference).collect();
        let clean = validate_destination_input(input, &refs)?;
        let mut saved = Err(DestinationError::new(
            400,
            format!("at most {MAX_DESTINATIONS} destinations"),
        ));
        self.inner.update(|list| {
            let at = list
                .iter()
                .position(|d| clean.id.is_some() && d["id"].as_str() == clean.id.as_deref());
            if at.is_none() && list.len() >= MAX_DESTINATIONS {
                return;
            }
            let id = clean.id.clone().unwrap_or_else(|| {
                let random = uuid::Uuid::new_v4().simple().to_string();
                format!("dest-{}", head(&random, 8))
            });
            let mut d = Map::new();
            d.insert("id".into(), id.into());
            d.insert("name".into(), clean.name.clone().into());
            d.insert("kind".into(), clean.kind.clone().into());
            d.insert("config".into(), json!(clean.config));
            if clean.auto_backup {
                d.insert("autoBackup".into(), true.into());
            }
            let first = at.and_then(|i| list.get(i)?.get("addedAt").cloned());
            d.insert("addedAt".into(), first.unwrap_or_else(|| now_ms().into()));
            let d = Value::Object(d);
            match at.and_then(|i| list.get_mut(i)) {
                Some(old) => *old = d.clone(),
                None => list.push(d.clone()),
            }
            saved = Ok(d);
        })?;
        saved
    }

    /// Forgets a destination; false when it was not stored. Nothing is deleted there.
    ///
    /// # Errors
    /// The settings cannot be read or written.
    pub fn remove(&self, id: &str) -> Outcome<bool> {
        let mut found = false;
        self.inner.update(|list| {
            let before = list.len();
            list.retain(|d| d["id"] != id);
            found = list.len() != before;
        })?;
        if found {
            self.inner.backup().last.remove(id);
        }
        Ok(found)
    }

    /// Turns the automatic backup on or off; `None` when the destination is not stored.
    ///
    /// # Errors
    /// The settings cannot be read or written.
    #[expect(clippy::fn_params_excessive_bools, reason = "the switch in Settings")]
    pub fn set_auto_backup(&self, id: &str, on: bool) -> Outcome<Option<Value>> {
        let mut found = None;
        self.inner.update(|list| {
            let Some(d) = list.iter_mut().find(|d| d["id"] == id) else {
                return;
            };
            if let Some(fields) = d.as_object_mut() {
                if on {
                    fields.insert("autoBackup".into(), true.into());
                } else {
                    fields.shift_remove("autoBackup");
                }
            }
            found = Some(d.clone());
        })?;
        Ok(found)
    }

    /// Whether the sign-in works and the destination answers.
    ///
    /// # Errors
    /// [`DestinationError`]: the connector was not run.
    pub fn check(&self, id: &str) -> Outcome<CheckResult> {
        let target = self.inner.target(&self.inner.find(id)?)?;
        let request = json!({ "destination": target.destination });
        let reply = self.inner.call("check", request, 60)?.reply;
        Ok(CheckResult {
            ok: reply.ok,
            detail: scrub_values(&reply.detail, &target.secrets),
        })
    }

    /// Sends entries of the vault, all or only `refs`. Two that would get one name there are both left out.
    ///
    /// # Errors
    /// [`DestinationError`]: nothing was sent.
    pub fn push(&self, id: &str, refs: Option<&[String]>) -> Outcome<PushResult> {
        self.inner.push(id, refs)
    }

    /// What the destination holds: names, tags and dates.
    ///
    /// # Errors
    /// [`DestinationError`]: the connector was not run.
    pub fn list(&self, id: &str) -> Outcome<ListResult> {
        self.inner.list(&self.inner.find(id)?)
    }

    /// Takes the entries this vault lacks or has older, all or only those of `refs`, into the vault. Either
    /// everything that was asked for comes, or nothing is written.
    ///
    /// # Errors
    /// [`DestinationError`]: nothing was written.
    pub fn pull(&self, id: &str, refs: Option<&[String]>) -> Outcome<PullResult> {
        self.inner.pull(id, refs)
    }

    /// Pushes what waits for its automatic backup now, and returns when every such push has ended.
    pub fn flush_auto_backup(&self) {
        let mut backup = self.inner.backup();
        backup.hurry = true;
        if !backup.running && !backup.pending.is_empty() {
            // No thread could be started for these.
            backup.running = true;
            drop(backup);
            self.inner.run_backups();
            backup = self.inner.backup();
        }
        self.inner.changed.notify_all();
        while backup.running {
            backup = self
                .inner
                .changed
                .wait(backup)
                .unwrap_or_else(PoisonError::into_inner);
        }
        backup.hurry = false;
    }

    /// What Settings shows: the add-on, the kinds, and each destination with its last automatic backup.
    ///
    /// # Errors
    /// The settings cannot be read.
    pub fn view(&self) -> Outcome<Value> {
        let status = self.inner.connector.status();
        let version = if status.installed {
            self.inner.connector.version()
        } else {
            None
        };
        let mut destinations = self.stored()?;
        let backup = self.inner.backup();
        for d in &mut destinations {
            let last = d["id"].as_str().and_then(|id| backup.last.get(id));
            if let (Some(last), Some(fields)) = (last, d.as_object_mut()) {
                fields.insert("lastAutoBackup".into(), json!(last));
            }
        }
        Ok(json!({
            "addon": { "installed": status.installed, "note": status.note, "version": version },
            "kinds": DESTINATION_KINDS,
            "destinations": destinations,
        }))
    }
}

impl Inner {
    fn backup(&self) -> MutexGuard<'_, Backup> {
        self.backup.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn stored(&self) -> Outcome<Vec<Value>> {
        self.settings
            .load()
            .map_err(|e| DestinationError::new(500, format!("the settings could not be read: {e}")))
    }

    fn update(&self, mut change: impl FnMut(&mut Vec<Value>)) -> Outcome<()> {
        self.settings.update(&mut change).map_err(|e| {
            DestinationError::new(500, format!("the settings could not be saved: {e}"))
        })
    }

    /// A stored destination, once the add-on is there to use it.
    fn find(&self, id: &str) -> Outcome<Value> {
        let all = self.stored()?;
        let found = all.into_iter().find(|d| d["id"] == id);
        let found = found.ok_or_else(|| DestinationError::new(404, "unknown destination"))?;
        let status = self.connector.status();
        if !status.installed {
            let why = format!("Enterprise add-on not installed: {}", status.note);
            return Err(DestinationError::new(409, why));
        }
        Ok(found)
    }

    /// The destination as the connector takes it: with the client secret in place of its ref.
    fn target(&self, d: &Value) -> Outcome<Target> {
        let mut config = d["config"].as_object().cloned().unwrap_or_default();
        let mut secrets = Vec::new();
        let by_secret = config.get("auth").is_some_and(|a| a == "client-secret");
        if d["kind"] == "azure-kv" && by_secret {
            let reference = config.shift_remove("clientSecretRef");
            let reference = reference.as_ref().and_then(Value::as_str).unwrap_or("");
            let secret = Some(reference)
                .filter(|r| is_vault_ref(r))
                .and_then(|r| self.store.get(r))
                .ok_or_else(|| {
                    let why = format!(
                        "the client secret \"{}\" is not in the vault",
                        head(reference, 80)
                    );
                    DestinationError::new(400, why)
                })?;
            config.insert("clientSecret".into(), secret.expose().into());
            secrets.push(secret.expose().to_owned());
        }
        Ok(Target {
            destination: json!({ "kind": d["kind"], "config": config }),
            secrets,
        })
    }

    /// Runs the connector on `request`, in a folder that is gone when this returns or panics.
    fn call(&self, verb: &str, mut request: Value, seconds: u64) -> Outcome<Answer> {
        let wants_values = verb == "pull";
        let no_folder = |e: &dyn fmt::Display| {
            DestinationError::new(500, format!("no private temp folder for the request: {e}"))
        };
        let dir = RequestDir((self.make_dir)(REQUEST_DIR_PREFIX).map_err(|e| no_folder(&e))?);
        let out = dir.0.join("pull.out.json");
        if wants_values {
            request["out"] = out.to_string_lossy().into();
        }
        let file = dir.0.join(format!("{verb}.request.json"));
        create_new_private(&file)
            .and_then(|mut f| f.write_all(request.to_string().as_bytes()))
            .map_err(|e| no_folder(&e))?;
        let reply = self
            .connector
            .run(verb, &file, Duration::from_secs(seconds));
        // Its text is cleaned of them, whether the pull worked or not.
        let values = wants_values.then(|| read_values(&out));
        Ok(Answer {
            reply,
            values: values.flatten(),
        })
    }

    /// The entries to send with their names there, all or only `refs`, and those that are not sent.
    fn to_send(&self, refs: Option<&[String]>) -> Outcome<(Vec<Item>, Vec<NotPushed>)> {
        let mut entries = self
            .store
            .export_entries()
            .map_err(|e| DestinationError::new(500, format!("the vault could not be read: {e}")))?;
        let mut skipped = Vec::new();
        let mut skip = |reference: &str, reason: String| {
            skipped.push(NotPushed {
                reference: reference.to_owned(),
                reason,
            });
        };
        if let Some(refs) = refs {
            for r in refs {
                if !entries.iter().any(|e| e.meta.reference == *r) {
                    skip(r, "not in the vault".to_owned());
                }
            }
            entries.retain(|e| refs.contains(&e.meta.reference));
        }
        let mut by_name: BTreeMap<String, Vec<VaultEntry>> = BTreeMap::new();
        for e in entries {
            match azure_secret_name(&e.meta.reference) {
                Ok(name) => by_name.entry(name).or_default().push(e),
                Err(why) => skip(&e.meta.reference, why),
            }
        }
        let mut items: Vec<Item> = Vec::new();
        for (name, group) in by_name {
            let group = match <[VaultEntry; 1]>::try_from(group) {
                Ok([entry]) => {
                    items.push(Item { name, entry });
                    continue;
                }
                Err(group) => group,
            };
            let all: Vec<&str> = group.iter().map(|e| e.meta.reference.as_str()).collect();
            let all = all.join(", ");
            for e in &group {
                skip(
                    &e.meta.reference,
                    format!(
                        "maps to the same destination name \"{name}\" as another entry ({all})"
                    ),
                );
            }
        }
        Ok((items, skipped))
    }

    fn push(&self, id: &str, refs: Option<&[String]>) -> Outcome<PushResult> {
        let d = self.find(id)?;
        let (items, skipped) = self.to_send(refs)?;
        let note = if skipped.is_empty() {
            String::new()
        } else {
            format!(" ({} skipped)", skipped.len())
        };
        if items.is_empty() {
            return Ok(PushResult {
                ok: skipped.is_empty(),
                pushed: Vec::new(),
                skipped,
                detail: format!("nothing to push{note}"),
            });
        }
        let target = self.target(&d)?;
        let mut values = target.secrets;
        values.extend(items.iter().map(|i| i.entry.value.expose().to_owned()));
        let (mut ok, mut pushed, mut details) = (true, Vec::new(), Vec::new());
        // A batch that fails stops the rest.
        for batch in items.chunks(PUSH_BATCH_SIZE) {
            let sent: Vec<Value> = batch
                .iter()
                .map(|Item { name, entry }| {
                    let m = &entry.meta;
                    let tags = lucid_secret_tags(&m.reference, m.kind.as_str(), m.added_at);
                    json!({ "name": name, "value": entry.value.expose(), "tags": tags })
                })
                .collect();
            let request = json!({ "destination": target.destination, "items": sent });
            let seconds = 30 + 2 * u64::try_from(batch.len()).unwrap_or(0);
            let reply = match self.call("put", request, seconds) {
                Ok(answer) => answer.reply,
                Err(e) if pushed.is_empty() => return Err(e),
                Err(e) => {
                    ok = false;
                    details.push(e.message);
                    break;
                }
            };
            for p in listed(&reply, "pushed") {
                let known = p["name"]
                    .as_str()
                    .and_then(|n| batch.iter().find(|i| i.name == n));
                if let Some(Item { name, entry }) = known {
                    pushed.push(Pushed {
                        reference: entry.meta.reference.clone(),
                        name: name.clone(),
                        version: p["version"]
                            .as_str()
                            .filter(|v| !v.is_empty())
                            .map(|v| scrub_values(v, &values)),
                    });
                }
            }
            details.push(reply.detail);
            if !reply.ok {
                ok = false;
                break;
            }
        }
        let details: Vec<String> = details.iter().map(|d| scrub_values(d, &values)).collect();
        let mut detail = details.join("; ");
        if !ok && !pushed.is_empty() {
            let (n, all) = (pushed.len(), items.len());
            detail = format!("{detail} (stopped after {n} of {all} pushed)");
        }
        detail.push_str(&note);
        Ok(PushResult {
            ok,
            pushed,
            skipped,
            detail,
        })
    }

    fn list(&self, d: &Value) -> Outcome<ListResult> {
        let target = self.target(d)?;
        let request = json!({ "destination": target.destination });
        let reply = self.call("list", request, 60)?.reply;
        let mut result = ListResult {
            ok: reply.ok,
            items: Vec::new(),
            unmapped: 0,
            detail: scrub_values(&reply.detail, &target.secrets),
        };
        if !reply.ok {
            return Ok(result);
        }
        let here = self.metas()?;
        for item in listed(&reply, "items") {
            let (name, tags) = (item["name"].as_str(), &item["tags"]);
            // Only one whose tag fits its own name is ours.
            let ours = tags["lucid-ref"].as_str().filter(|r| {
                is_vault_ref(r) && name.is_some() && azure_secret_name(r).ok().as_deref() == name
            });
            let (Some(name), Some(reference)) = (name, ours) else {
                result.unmapped += 1;
                continue;
            };
            let updated_on = item["updatedOn"].as_str();
            let there = updated_on.and_then(date_parse);
            let local = match here.get(reference) {
                None => LocalCopy::Missing,
                Some(m) if there.is_some_and(|t| t > m.updated_at) => LocalCopy::Older,
                Some(_) => LocalCopy::Current,
            };
            result.items.push(RemoteItem {
                name: name.to_owned(),
                reference: reference.to_owned(),
                kind: tags["lucid-kind"]
                    .as_str()
                    .and_then(VaultKind::from_name)
                    .map(VaultKind::as_str),
                updated_on: updated_on.map(str::to_owned),
                local,
            });
        }
        result
            .items
            .sort_by(|a, b| compare_refs(&a.reference, &b.reference));
        Ok(result)
    }

    /// The vault's entries by ref. One that cannot be read is not an empty one.
    fn metas(&self) -> Outcome<BTreeMap<String, VaultEntryMeta>> {
        let read = self.store.vault().read();
        if let Some(why) = read.problem {
            let why = format!("the vault could not be read: {why}");
            return Err(DestinationError::new(500, why));
        }
        let all = read.entries.iter();
        Ok(all.map(|(r, e)| (r.clone(), e.meta.clone())).collect())
    }

    /// The pulled secrets as entries for the vault, and how many it holds already.
    fn to_import(
        &self,
        wanted: &[&RemoteItem],
        values: &BTreeMap<String, String>,
    ) -> Outcome<(Vec<ImportEntry>, usize)> {
        let here = self.metas()?;
        let mut entries = Vec::new();
        let mut unchanged = 0;
        for item in wanted {
            let reference = &item.reference;
            let value = values.get(&item.name).map_or("", String::as_str);
            let held = here.get(reference);
            if held.is_some()
                && self
                    .store
                    .get(reference)
                    .is_some_and(|v| v.expose() == value)
            {
                unchanged += 1;
                continue;
            }
            let there = item.updated_on.as_deref().and_then(date_parse);
            let updated_at = there.unwrap_or_else(|| js_number(now_ms()));
            let meta = match held {
                Some(m) => VaultMetaPatch {
                    updated_at: Some(updated_at),
                    ..VaultMetaPatch::from(m)
                },
                None => VaultMetaPatch {
                    kind: Some(
                        item.kind
                            .and_then(VaultKind::from_name)
                            .unwrap_or(VaultKind::Other),
                    ),
                    label: Some(reference.clone()),
                    source: Some(VaultSource::DestinationPull),
                    env_name: reference
                        .strip_prefix("key:")
                        .filter(|n| is_env_name(n))
                        .map(str::to_owned),
                    added_at: Some(updated_at),
                    updated_at: Some(updated_at),
                    ..VaultMetaPatch::default()
                },
            };
            entries.push(ImportEntry {
                reference: reference.clone(),
                value: value.into(),
                meta,
            });
        }
        Ok((entries, unchanged))
    }

    fn pull(&self, id: &str, refs: Option<&[String]>) -> Outcome<PullResult> {
        let d = self.find(id)?;
        let listed = self.list(&d)?;
        let nothing = |ok, detail| PullResult {
            ok,
            detail,
            ..PullResult::default()
        };
        if !listed.ok {
            return Ok(nothing(false, listed.detail));
        }
        let wanted: Vec<&RemoteItem> = listed
            .items
            .iter()
            .filter(|i| i.local != LocalCopy::Current)
            .filter(|i| refs.is_none_or(|r| r.contains(&i.reference)))
            .collect();
        if wanted.is_empty() {
            let why = "this vault already holds the newest copy of every LUCID entry there";
            return Ok(nothing(true, why.to_owned()));
        }
        let target = self.target(&d)?;
        let names: Vec<&str> = wanted.iter().map(|i| i.name.as_str()).collect();
        let request = json!({ "destination": target.destination, "names": names });
        let seconds = (30 + 2 * u64::try_from(wanted.len()).unwrap_or(0)).min(15 * 60);
        let Answer { reply, values } = self.call("pull", request, seconds)?;
        let mut secrets = target.secrets;
        secrets.extend(values.iter().flatten().map(|(_, v)| v.clone()));
        let clean = |text: &str| scrub_values(text, &secrets);
        if !reply.ok {
            return Ok(nothing(false, clean(&reply.detail)));
        }
        let Some(values) = values else {
            let why =
                "the connector reported success but its out file was unreadable; nothing written";
            return Ok(nothing(false, why.to_owned()));
        };
        let value_of = |i: &RemoteItem| values.get(&i.name).filter(|v| !v.is_empty());
        let missing: Vec<&str> = wanted
            .iter()
            .filter(|i| value_of(i).is_none())
            .map(|i| i.name.as_str())
            .collect();
        if !missing.is_empty() {
            let why = format!(
                "the out file lacked {} of {} secret(s) ({}); nothing written",
                missing.len(),
                wanted.len(),
                head(&missing.join(", "), 300)
            );
            return Ok(nothing(false, why));
        }
        let (entries, unchanged) = self.to_import(&wanted, &values)?;
        let mut counts = ImportCounts::default();
        if !entries.is_empty() {
            counts = match self.store.import_entries_readable(&entries) {
                Ok(counts) => counts,
                Err(e) => {
                    let why = format!("the vault did not take the pulled entries: {e}");
                    return Ok(nothing(false, clean(&why)));
                }
            };
        }
        let written: Vec<String> = entries.into_iter().map(|e| e.reference).collect();
        if counts.added + counts.updated > 0 {
            self.use_keys(&written);
        }
        Ok(PullResult {
            ok: true,
            added: counts.added,
            updated: counts.updated,
            unchanged,
            skipped: counts.skipped,
            refs: written,
            detail: format!(
                "pulled {} secret(s): {} added, {} updated, {unchanged} unchanged, {} skipped (newer here)",
                wanted.len(),
                counts.added,
                counts.updated,
                counts.skipped
            ),
        })
    }

    /// Provider keys that came in go into the engine's environment, unless the name is a reserved one.
    fn use_keys(&self, refs: &[String]) {
        for r in refs {
            if let Some(name) = r.strip_prefix("key:").filter(|n| may_hold_global_env(n))
                && let Some(value) = self.store.get(r)
            {
                self.env.set(name, value.expose());
            }
        }
        self.env.refresh();
    }

    // ---- automatic backup ----

    fn backup_targets(&self) -> Vec<Value> {
        let mut all = self.stored().unwrap_or_default();
        all.retain(|d| d["autoBackup"] == true);
        all
    }

    /// Notes a stored secret, and starts the thread that will push it unless one waits already.
    fn queue_backup(this: &Arc<Inner>, reference: &str) {
        if this.backup_targets().is_empty() {
            return;
        }
        let mut backup = this.backup();
        if !backup.pending.iter().any(|r| r == reference) {
            backup.pending.push(reference.to_owned());
        }
        if backup.running {
            return;
        }
        let inner = Arc::clone(this);
        let started = thread::Builder::new()
            .name("vault-backup".to_owned())
            .spawn(move || inner.run_backups());
        match started {
            Ok(_) => backup.running = true,
            // The entry waits for the next one that is stored.
            Err(e) => crate::note(format_args!(
                "[vault-dest] auto-backup could not start: {e}"
            )),
        }
    }

    /// Waits for a burst to end, pushes it, and ends when nothing came meanwhile.
    fn run_backups(&self) {
        let _done = Running(self);
        let mut backup = self.backup();
        while !backup.pending.is_empty() {
            let deadline = Instant::now() + BACKUP_DELAY;
            while !backup.hurry {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                backup = self
                    .changed
                    .wait_timeout(backup, left)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
            let refs = std::mem::take(&mut backup.pending);
            drop(backup);
            for d in self.backup_targets() {
                self.back_up_to(&d, &refs);
            }
            backup = self.backup();
        }
        // Under the lock, so that an entry stored now starts a new thread.
        backup.running = false;
    }

    fn back_up_to(&self, d: &Value, refs: &[String]) {
        let id = d["id"].as_str().unwrap_or_default();
        let (ok, pushed, detail) = match self.push(id, Some(refs)) {
            Ok(r) => (r.ok, r.pushed.len(), r.detail),
            Err(e) => (false, 0, e.message),
        };
        crate::note(format_args!(
            "[vault-dest] auto-backup to {} ({}): {}, {pushed} of {} pushed: {detail}",
            d["name"],
            d["kind"].as_str().unwrap_or_default(),
            if ok { "ok" } else { "failed" },
            refs.len()
        ));
        let status = BackupStatus {
            at: now_ms(),
            ok,
            pushed,
            detail,
        };
        self.backup().last.insert(id.to_owned(), status);
    }
}

/// Says that the backup thread has ended, also after a panic.
struct Running<'a>(&'a Inner);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0.backup().running = false;
        }
        self.0.changed.notify_all();
    }
}

/// The array `field` of the connector's answer.
fn listed<'a>(reply: &'a ConnectorReply, field: &str) -> impl Iterator<Item = &'a Value> {
    let list = reply.reply.as_ref().and_then(|r| r.get(field)?.as_array());
    list.into_iter().flatten()
}

/// The texts of a pull's answer; `None` when it is not there or no object.
fn read_values(out: &Path) -> Option<BTreeMap<String, String>> {
    let file = open_no_follow(out, fs::OpenOptions::new().read(true)).ok()?;
    let is_file = file.metadata().is_ok_and(|m| m.is_file());
    let bytes = is_file.then(|| read_open(file, MAX_PULLED).ok())??;
    let Ok(Value::Object(all)) = serde_json::from_slice(&bytes) else {
        return None;
    };
    let texts = all.into_iter().filter_map(|(k, v)| match v {
        Value::String(v) => Some((k, v)),
        _ => None,
    });
    Some(texts.collect())
}

fn now_ms() -> u64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a date in milliseconds is far below 2^53"
)]
fn js_number(ms: u64) -> f64 {
    ms as f64
}
