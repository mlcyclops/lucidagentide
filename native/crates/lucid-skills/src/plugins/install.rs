// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Gated install and uninstall of `.lplugin` packages: the port of `desktop/plugins/install.ts`.
//!
//! In this order, and nothing reaches the installed folder unless every one passes: download (https, a size cap,
//! the managed egress policy), manifest, hashes, signature, Authenticode (daemon on Windows), scan. The outside
//! world is an [`InstallHost`]. Every call blocks.
//!
//! One process at a time writes `plugins/<id>/` (a common lock), and one at a time the ledger.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::hash::BuildHasher;
use std::io::{self, Read, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lucid_base::common_lock::FileLock;
use lucid_base::unzip::{Unpacked, read_all_zip_entries};
use lucid_policy::managed_config::ManagedEgressPolicy;
use lucid_policy::network_whitelist::{managed_host_problem, normalize_host};
use lucid_session::util::{js_num, js_number, slice_utf16};
use serde::Serialize;
use serde_json::{Value, json};
use url::Url;

use super::authenticode::{needs_authenticode, probe_authenticode};
use super::installed::{
    Installed, InstalledWorld, Source, list_installed_worlds, plugin_data_root, plugins_root,
    read_installed, world_package_name, world_package_path,
};
use super::ledger::{self, RecordOptions, Recorded, now_iso};
use super::manifest::{
    Kind, Manifest, PLUGIN_LICENSE, PLUGIN_MANIFEST, PLUGIN_SIGNATURE, Section, Tier, valid_id,
};
use super::package::{
    ADDONS_INDEX, Gate, OfferedAddon, Refusal, TrustedKey, Verified, declared_id,
    parse_offered_index, payload, sha256_hex, trusted_plugin_keys, verify_entries,
};
use crate::host::{Block, GateDecision};
use crate::lock::Locks;

/// Download ceiling (compressed).
pub const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;
/// Expansion ceiling (uncompressed).
pub const MAX_EXPANDED_BYTES: u64 = 1024 * 1024 * 1024;
/// One scanner request's share of a file, in UTF-16 code units.
const SCAN_SLICE_UNITS: usize = 200_000;
/// The longest a download may take.
pub const DOWNLOAD_TIMEOUT: Duration = Duration::from_mins(10);
/// The longest an install waits for another one of the same plugin.
const PLUGIN_LOCK_WAIT: Duration = Duration::from_mins(10);
const LEDGER_LOCK_WAIT: Duration = Duration::from_secs(30);
/// The longest LICENSE text a card shows, in UTF-16 code units.
const LICENSE_UNITS: usize = 256 * 1024;

/// The store plugins on sale (`sale: "buy"` and `available` in `desktop/renderer/plugin_catalog.ts`): they
/// install only from their card. A differential test holds this list to the TypeScript one.
pub const STORE_IDS: &[&str] = &[
    "pathfinder",
    "myhome",
    "agentictrade187",
    "bundle-patron",
    "bundle-sponsor",
    "world-christmas",
    "world-valentines",
    "world-football",
    "world-st-patricks",
    "world-soccer",
    "world-baseball",
    "world-basketball",
    "world-hockey",
    "world-winter-games",
    "world-summer-games",
    "world-golf",
    "world-tennis",
    "world-horse-racing",
    "world-bowling",
    "world-figure-skating",
    "world-extreme-sports",
    "world-wave-riders",
    "world-swim-dive",
    "world-esports",
    "world-dog-show",
    "world-farm",
    "world-talent-show",
    "world-circus",
    "world-magic-show",
    "world-chef-showdown",
    "world-hospital",
    "world-university",
    "world-construction",
    "world-grand-prix",
    "world-field-exercise",
    "world-flight-deck",
    "world-flight-line",
    "world-boot-camp",
    "world-sea-rescue",
    "world-orbital-ops",
    "world-cyber-ops",
    "world-special-operations",
    "world-florida",
    "world-texas",
    "world-california",
    "world-new-york",
    "world-pennsylvania",
    "world-ohio",
    "world-georgia",
    "world-north-carolina",
    "world-new-jersey",
    "world-virginia",
    "world-illinois",
    "world-michigan",
    "world-washington",
    "world-arizona",
    "world-tennessee",
    "world-massachusetts",
    "world-indiana",
    "world-missouri",
    "world-maryland",
    "world-colorado",
    "world-wisconsin",
    "world-minnesota",
    "world-south-carolina",
    "world-alabama",
    "world-louisiana",
    "world-kentucky",
    "world-oregon",
    "world-oklahoma",
    "world-connecticut",
    "world-utah",
    "world-nevada",
    "world-iowa",
    "world-arkansas",
    "quantum-cloak",
];

/// Where things lie, and what of the environment decides.
#[derive(Debug, Clone)]
#[expect(clippy::exhaustive_structs, reason = "built by the engine and tests")]
pub struct Places {
    /// `plugins/`.
    pub plugins_root: PathBuf,
    /// `plugin-data/`.
    pub data_root: PathBuf,
    /// The attempt log (`LUCID_PLUGIN_LOG_PATH`, else `~/.omp/lucid-plugins.jsonl`).
    pub log_path: PathBuf,
    /// The user's home folder: where the write locks lie.
    pub home: PathBuf,
    /// `LUCID_APP_VERSION`, logged with an attempt.
    pub app_version: Option<String>,
    /// Plain http downloads.
    pub loopback_http: Loopback,
    /// Node's platform name: `linux`, `darwin` or `win32`.
    pub platform: &'static str,
    /// The environment the Windows signature check reads the system folder from.
    pub env: HashMap<String, String>,
}

impl Places {
    /// As the TypeScript reads them from `env` and the home folder.
    pub fn from_env(env: HashMap<String, String>, home: &Path) -> Self {
        let named = |name: &str| env.get(name).filter(|v| !v.is_empty());
        Self {
            plugins_root: plugins_root(&env, home),
            data_root: plugin_data_root(&env, home),
            log_path: named("LUCID_PLUGIN_LOG_PATH").map_or_else(
                || home.join(".omp").join("lucid-plugins.jsonl"),
                PathBuf::from,
            ),
            home: home.to_owned(),
            app_version: env.get("LUCID_APP_VERSION").cloned(),
            loopback_http: match env.get("LUCID_PLUGIN_DEV_LOOPBACK").map(String::as_str) {
                Some("1") => Loopback::Allowed,
                _ => Loopback::Refused,
            },
            platform: node_platform(),
            env,
        }
    }
}

fn node_platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        os => os,
    }
}

fn node_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        arch => arch,
    }
}

/// `LUCID_ADDONS_DIR`, else `<resources>/addons`: the offered add-ons folder.
pub fn addons_dir<S: BuildHasher>(env: &HashMap<String, String, S>, resources: &Path) -> PathBuf {
    env.get("LUCID_ADDONS_DIR")
        .filter(|v| !v.is_empty())
        .map_or_else(|| resources.join("addons"), PathBuf::from)
}

/// The answer to a download request.
#[expect(clippy::exhaustive_structs, reason = "built by the engine's client")]
pub struct Fetched {
    /// The HTTP status.
    pub status: u16,
    /// The `content-length` header as sent.
    pub content_length: Option<String>,
    /// The body; `None` when the answer has none.
    pub body: Option<Box<dyn Read + Send>>,
}

impl std::fmt::Debug for Fetched {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fetched")
            .field("status", &self.status)
            .field("content_length", &self.content_length)
            .finish_non_exhaustive()
    }
}

/// What the installer needs of the engine around it.
pub trait InstallHost: Send + Sync {
    /// The gate over one text, failing closed, as [`crate::host::SkillsHost::scan`].
    ///
    /// # Errors
    /// There is no scanner at all.
    fn scan(&self, text: &str) -> Result<GateDecision, String>;
    /// Records a refusal for the Security panel.
    fn record_block(&self, block: &Block);
    /// `security.egress` of the managed policy in force now.
    fn managed_egress(&self) -> Option<ManagedEgressPolicy>;
    /// One GET of `url`. The client must **not follow redirects** (give the 3xx status back), must send no
    /// credentials of the user, and must end a connect or a read that stalls; `timeout` bounds the whole.
    ///
    /// # Errors
    /// Why there is no answer, without the URL's query.
    fn fetch(&self, url: &str, timeout: Duration) -> Result<Fetched, String>;
    /// Called after every gate passed and before the installed version changes: the runtime stops the plugin.
    ///
    /// # Errors
    /// It cannot be stopped; nothing is changed then.
    fn before_switch(&self, id: &str) -> Result<(), String> {
        let _ = id;
        Ok(())
    }
    /// The Windows signature check of one file.
    ///
    /// # Errors
    /// Why it is refused.
    fn authenticode(&self, env: &HashMap<String, String>, file: &Path) -> Result<(), String> {
        probe_authenticode(env, file)
    }
}

/// An install that happened.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the route's answer")]
pub struct Done {
    /// The plugin.
    pub id: String,
    /// Its version.
    pub version: String,
    /// A trusted publisher signed it.
    pub signed: bool,
    /// Which one.
    pub key_id: Option<String>,
}

/// An install or inspection that did not.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the route's answer")]
pub struct Failed {
    /// The gate.
    pub gate: Gate,
    /// Why.
    pub reason: String,
    /// The attempt log, when it was written to.
    pub log_path: Option<PathBuf>,
}

impl Failed {
    /// `{ ok: false, gate, reason, logPath? }`.
    pub fn reply(&self) -> Value {
        let mut out = json!({ "ok": false, "gate": self.gate.as_str(), "reason": self.reason });
        if let (Some(map), Some(path)) = (out.as_object_mut(), &self.log_path) {
            map.insert("logPath".to_owned(), path.to_string_lossy().into());
        }
        out
    }
}

impl From<Refusal> for Failed {
    fn from(r: Refusal) -> Self {
        Self {
            gate: r.gate,
            reason: r.reason,
            log_path: None,
        }
    }
}

/// `InstallResult` of the TypeScript.
pub type InstallResult = Result<Done, Failed>;

/// The JSON of an [`InstallResult`].
pub fn install_reply(result: &InstallResult) -> Value {
    match result {
        Ok(d) => {
            let mut out =
                json!({ "ok": true, "id": d.id, "version": d.version, "signed": d.signed });
            if let (Some(map), Some(key)) = (out.as_object_mut(), &d.key_id) {
                map.insert("keyId".to_owned(), key.as_str().into());
            }
            out
        }
        Err(failed) => failed.reply(),
    }
}

/// What the confirmation sheet of a private install shows. `sha256` names exactly the reviewed bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(
    clippy::exhaustive_structs,
    reason = "the route's answer, with ok added"
)]
pub struct Inspected {
    /// The plugin.
    pub id: String,
    /// For the user.
    pub name: String,
    /// Its version.
    pub version: String,
    /// Who made it.
    pub publisher: String,
    /// What it is.
    pub kind: Kind,
    /// What it declares.
    pub permissions: Vec<String>,
    /// It offers an MCP server.
    pub has_mcp: bool,
    /// A trusted publisher signed it.
    pub signed: bool,
    /// Which one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    /// Of the file.
    pub sha256: String,
    /// The installed private version this replaces.
    pub replaces: Option<String>,
}

/// The JSON of an inspection.
pub fn inspect_reply(result: &Result<Inspected, Failed>) -> Value {
    match result {
        Ok(i) => {
            let mut out = serde_json::to_value(i).unwrap_or_default();
            if let Some(map) = out.as_object_mut() {
                map.insert("ok".to_owned(), true.into());
            }
            out
        }
        Err(failed) => failed.reply(),
    }
}

/// What the user confirmed on the sheet.
#[derive(Debug, Clone, Default)]
#[expect(clippy::exhaustive_structs, reason = "the route's input")]
pub struct Confirm {
    /// Of the reviewed bytes.
    pub sha256: String,
    /// The unsigned warning was accepted.
    pub accept_unsigned: bool,
    /// The file is an add-on this build offers: it must carry this id and be signed.
    pub offered_id: Option<String>,
}

/// The plugin's writable state at an uninstall.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the TS flag")]
pub enum Data {
    /// Stays.
    Keep,
    /// Goes.
    Remove,
}

/// The installed LICENSE of a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "the route's answer")]
pub struct License {
    /// The plugin.
    pub id: String,
    /// Its version.
    pub version: String,
    /// The text, capped.
    pub text: String,
}

/// The installer. Cheap to clone.
#[derive(Clone)]
#[expect(missing_debug_implementations, reason = "the host is the engine's")]
pub struct Installer {
    /// Where.
    pub places: Places,
    /// The publisher keys: those built in, or a test's.
    pub trusted: Vec<TrustedKey>,
    /// The download cap.
    pub max_download_bytes: u64,
    host: Arc<dyn InstallHost>,
}

/// A staging folder, removed when it was not moved into place.
struct Staging(PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn random_hex(bytes: usize) -> io::Result<String> {
    let mut buf = vec![0; bytes];
    getrandom::fill(&mut buf).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(crate::js::hex(&buf))
}

/// `rmSync(path, { recursive: true, force: true })`: a link goes, not what it leads to.
fn remove_all(path: &Path) -> io::Result<()> {
    let removed = match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) => Err(e),
    };
    match removed {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// `isScannerUnavailable` of `desktop/kb_pack.ts`: a block because the scanner could not run.
pub fn is_scanner_unavailable(reason: &str) -> bool {
    let r = reason.to_lowercase();
    let timed_out = r.match_indices("scan timeout after ").any(|(at, m)| {
        let rest = r.get(at + m.len()..).unwrap_or_default();
        let after = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        after.len() < rest.len() && after.starts_with("ms")
    });
    [
        "scan unavailable",
        "scanner not running",
        "scanner stdin not writable",
        "write to scanner failed",
        "malformed scan response",
    ]
    .iter()
    .any(|m| r.contains(m))
        || timed_out
}

/// Text the scanner reads: a known text extension, or a file without one and with no NUL byte.
pub fn is_scannable_text(name: &str, data: &[u8]) -> bool {
    const TEXT: &[&str] = &[
        "cjs", "js", "mjs", "ts", "tsx", "jsx", "json", "html", "htm", "css", "md", "txt", "py",
        "svg", "xml", "yaml", "yml", "toml", "ini", "cfg", "sh", "ps1", "bat", "cmd", "map", "csv",
        "env", "lock",
    ];
    if let Some((_, ext)) = name.rsplit_once('.')
        && TEXT.iter().any(|t| ext.eq_ignore_ascii_case(t))
    {
        return true;
    }
    let base = name.rsplit('/').next().unwrap_or(name);
    !base.contains('.') && !data.iter().take(8192).any(|&b| b == 0)
}

/// Cuts `s` where JavaScript's `slice` would, every [`SCAN_SLICE_UNITS`] code units, never splitting a pair (it
/// goes whole to the earlier slice).
fn scan_slices(s: &str) -> impl Iterator<Item = &str> {
    let mut units = 0;
    let mut next = SCAN_SLICE_UNITS;
    let mut from = 0;
    let mut chars = s.char_indices();
    std::iter::from_fn(move || {
        for (at, c) in chars.by_ref() {
            units += c.len_utf16();
            if units >= next {
                next += SCAN_SLICE_UNITS;
                let start = std::mem::replace(&mut from, at + c.len_utf8());
                return s.get(start..from);
            }
        }
        let start = std::mem::replace(&mut from, s.len());
        s.get(start..).filter(|rest| !rest.is_empty())
    })
}

/// Whether plain http to loopback is taken (`LUCID_PLUGIN_DEV_LOOPBACK=1`, for smoke runs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the TS flag")]
pub enum Loopback {
    /// https only.
    Refused,
    /// http to 127.0.0.1 and localhost too.
    Allowed,
}

/// `downloadUrlProblem`: why a download URL is not taken.
pub fn download_url_problem(url: &str, loopback_http: Loopback) -> Option<&'static str> {
    let Ok(u) = Url::parse(url) else {
        return Some("not a valid URL");
    };
    if !u.username().is_empty() || u.password().is_some_and(|p| !p.is_empty()) {
        return Some("credentials in the URL are not allowed");
    }
    let allowed = loopback_http == Loopback::Allowed
        && u.scheme() == "http"
        && matches!(u.host_str(), Some("127.0.0.1" | "localhost"));
    if u.scheme() == "https" || allowed {
        return None;
    }
    Some("plugin downloads must use https")
}

/// `privatePluginProblem`: why a verified package does not install from a file. Premium and Government stay
/// with the store, a store id stays with its card, and a store install is never displaced.
pub fn private_plugin_problem(m: &Manifest, installed: Option<&Installed>) -> Option<String> {
    if m.kind == Kind::World {
        return Some("a Lucid Agent World installs from Import world file under Lucid Agent Worlds in the Plugins drawer".into());
    }
    if m.tier != Tier::Free {
        return Some(
            "a premium plugin installs only from the LUCID store, where its license is checked"
                .into(),
        );
    }
    if m.section != Section::Civilian {
        return Some("a Government plugin installs only from the LUCID store, after government access is verified".into());
    }
    if STORE_IDS.contains(&m.id.as_str()) {
        return Some(format!(
            "\"{}\" is a LUCID store plugin; install it from its card",
            m.id
        ));
    }
    if installed.is_some_and(|i| i.source == Source::Catalog) {
        return Some(format!(
            "\"{}\" is installed from the LUCID store; remove it before installing a private copy",
            m.id
        ));
    }
    None
}

/// `readOfferedAddons`: the add-ons of `<dir>/index.json`. A missing or unreadable index offers nothing.
pub fn read_offered_addons(dir: &Path) -> Vec<OfferedAddon> {
    fs::read(dir.join(ADDONS_INDEX))
        .ok()
        .and_then(|b| lucid_base::json::parse(&String::from_utf8_lossy(&b)).ok())
        .map(|raw| parse_offered_index(&raw))
        .unwrap_or_default()
}

/// The package file the user picked: one open file for the checks and the read.
fn read_package_file(path: &Path) -> Result<Vec<u8>, String> {
    // `isAbsolute` of Node takes a rooted path without a drive too.
    if !path.has_root() {
        return Err("choose a .lplugin.zip file".into());
    }
    if !path
        .to_string_lossy()
        .to_ascii_lowercase()
        .ends_with(".zip")
    {
        return Err("a plugin package is a .lplugin.zip file".into());
    }
    let missing = |_| "that file does not exist".to_owned();
    let not_a_file = || "that is not a file".to_owned();
    // Asked before the open: opening a pipe would block.
    if !fs::metadata(path).map_err(missing)?.is_file() {
        return Err(not_a_file());
    }
    let file = File::open(path).map_err(missing)?;
    let unreadable = |e: io::Error| format!("could not read the file: {e}");
    let stat = file.metadata().map_err(unreadable)?;
    if !stat.is_file() {
        return Err(not_a_file());
    }
    if stat.len() > MAX_DOWNLOAD_BYTES {
        return Err(format!(
            "package is {} bytes, over the {MAX_DOWNLOAD_BYTES}-byte limit",
            stat.len()
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_DOWNLOAD_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    if u64::try_from(bytes.len()).map_or(true, |n| n > MAX_DOWNLOAD_BYTES) {
        return Err(format!(
            "package is over the {MAX_DOWNLOAD_BYTES}-byte limit"
        ));
    }
    Ok(bytes)
}

impl Installer {
    /// The installer of this machine, trusting the built in publisher.
    pub fn new(places: Places, host: Arc<dyn InstallHost>) -> Self {
        Self {
            places,
            trusted: trusted_plugin_keys(),
            max_download_bytes: MAX_DOWNLOAD_BYTES,
            host,
        }
    }

    /// The engine around.
    pub fn host(&self) -> &dyn InstallHost {
        &*self.host
    }

    fn root(&self) -> &Path {
        &self.places.plugins_root
    }

    /// `logPluginAttempt`: appends one line to the attempt log. Never fails; `null` fields are left out. A URL
    /// is logged without its query, which can be a credential.
    pub fn log_attempt(&self, entry: &Value) -> PathBuf {
        let path = self.places.log_path.clone();
        let mut line = json!({
            "at": now_iso(),
            "platform": format!("{}-{}", node_platform(), node_arch()),
        });
        if let Some(map) = line.as_object_mut() {
            if let Some(version) = &self.places.app_version {
                map.insert("appVersion".to_owned(), version.as_str().into());
            }
            for (k, v) in entry.as_object().into_iter().flatten() {
                if !v.is_null() {
                    map.insert(k.clone(), v.clone());
                }
            }
        }
        // A diagnostic never breaks the operation it describes.
        let _ = (|| -> io::Result<()> {
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
            file.write_all(format!("{line}\n").as_bytes())
        })();
        path
    }

    fn record_block(&self, gate: Gate, reason: String) {
        self.host.record_block(&Block {
            tool: "plugin_install",
            severity: "high",
            findings: gate.as_str().to_owned(),
            reason,
        });
    }

    /// The write lock of `plugins/<id>`.
    pub(crate) fn lock_plugin(&self, id: &str) -> io::Result<FileLock> {
        self.lock_plugin_within(id, PLUGIN_LOCK_WAIT)
    }

    /// [`Self::lock_plugin`] with its own wait.
    pub(crate) fn lock_plugin_within(&self, id: &str, wait: Duration) -> io::Result<FileLock> {
        Locks::of_home(&self.places.home).writer(&self.root().join(id), wait)
    }

    /// The write lock of the ledger of this plugins folder.
    pub(crate) fn lock_ledger(&self) -> io::Result<FileLock> {
        Locks::of_home(&self.places.home)
            .writer(&ledger::ledger_path(self.root()), LEDGER_LOCK_WAIT)
    }

    fn download(&self, url: &str) -> Result<Vec<u8>, String> {
        let cap = self.max_download_bytes;
        let started = Instant::now();
        let answer = self
            .host
            .fetch(url, DOWNLOAD_TIMEOUT)
            .map_err(|e| format!("download failed: {e}"))?;
        if (300..400).contains(&answer.status) {
            return Err("download failed: unexpected redirect".into());
        }
        if !(200..300).contains(&answer.status) {
            return Err(format!("download failed ({})", answer.status));
        }
        let declared = js_number(&Value::from(answer.content_length.as_deref().unwrap_or("")));
        // Both are exact up to 2^53, far over any cap.
        if declared.is_finite()
            && declared > serde_json::Number::from(cap).as_f64().unwrap_or(f64::MAX)
        {
            return Err(format!(
                "package is {} bytes, over the {cap}-byte limit",
                js_num(declared)
            ));
        }
        let Some(mut body) = answer.body else {
            return Err("download returned no body".into());
        };
        let mut bytes = Vec::new();
        let mut chunk = vec![0; 64 * 1024];
        loop {
            if started.elapsed() > DOWNLOAD_TIMEOUT {
                return Err("download interrupted: the download timed out".into());
            }
            let n = match body.read(&mut chunk) {
                Ok(0) => return Ok(bytes),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("download interrupted: {e}")),
            };
            if u64::try_from(bytes.len() + n).map_or(true, |total| total > cap) {
                return Err(format!("package exceeds the {cap}-byte limit"));
            }
            bytes.extend_from_slice(chunk.get(..n).unwrap_or_default());
        }
    }

    /// `installPluginFromUrl`: downloads a package and installs it through every gate.
    ///
    /// # Errors
    /// The gate that refused.
    pub fn install_from_url(&self, url: &str, expect_id: &str) -> InstallResult {
        let started = Instant::now();
        let source = if url.is_empty() {
            "(no url)"
        } else {
            url.split('?').next().unwrap_or(url)
        };
        let log = |gate: Gate, reason: &str| {
            self.log_attempt(&json!({
                "action": "install", "source": source, "expectId": expect_id, "ok": false,
                "gate": gate.as_str(), "reason": reason, "ms": elapsed_ms(started),
            }))
        };
        // A request without a valid id is a caller's fault, not a refused package: no block is filed.
        if !valid_id(expect_id) {
            let log_path = log(Gate::Manifest, "invalid plugin id");
            return Err(Failed {
                gate: Gate::Manifest,
                reason: "invalid plugin id".into(),
                log_path: Some(log_path),
            });
        }
        let fail = |refusal: Refusal| {
            self.record_block(
                refusal.gate,
                format!(
                    "plugin \"{expect_id}\" refused at the {} gate: {}",
                    refusal.gate.as_str(),
                    refusal.reason
                ),
            );
            let log_path = log(refusal.gate, &refusal.reason);
            Failed {
                gate: refusal.gate,
                reason: refusal.reason,
                log_path: Some(log_path),
            }
        };
        let download = |reason: String| fail(Refusal::new(Gate::Download, reason));
        if let Some(problem) = download_url_problem(url, self.places.loopback_http) {
            return Err(download(problem.to_owned()));
        }
        if managed_host_problem(self.host.managed_egress().as_ref(), url).is_some() {
            let host = normalize_host(url);
            return Err(download(format!(
                "your organization's network policy does not allow downloads from {}",
                host.as_deref().unwrap_or("this address")
            )));
        }
        let bytes = self.download(url).map_err(download)?;
        let done = self.install_bytes(&bytes, expect_id).map_err(fail)?;
        self.log_attempt(&json!({
            "action": "install", "source": source, "expectId": expect_id, "ok": true, "id": done.id,
            "version": done.version, "signed": done.signed, "keyId": done.key_id,
            "ms": elapsed_ms(started),
        }));
        Ok(done)
    }

    /// `installPluginBytes`: installs package bytes as a store install. Logs no attempt.
    ///
    /// # Errors
    /// The gate that refused.
    pub fn install_bytes(&self, bytes: &[u8], expect_id: &str) -> Result<Done, Refusal> {
        let (entries, verified) = self.verify_bytes(bytes, Some(expect_id))?;
        let held = self
            .lock_plugin(&verified.manifest.id)
            .map_err(|e| locked_out(&e))?;
        self.install_verified(&held, bytes, &entries, &verified, Source::Catalog)
    }

    /// `verifyPackageBytes`: the gates that need no disk: archive, manifest, hashes, signature. Without
    /// `expect_id` the manifest's own id is taken.
    ///
    /// # Errors
    /// The gate that refused.
    pub fn verify_bytes(
        &self,
        bytes: &[u8],
        expect_id: Option<&str>,
    ) -> Result<(Vec<Unpacked>, Verified), Refusal> {
        let entries = unpack(bytes)?;
        let id = match expect_id {
            Some(id) => id.to_owned(),
            None => declared_id(&entries).ok_or_else(no_id)?,
        };
        let verified = verify_entries(&entries, &id, &self.trusted)?;
        Ok((entries, verified))
    }

    /// Unpacks a verified package beside the installed version, runs the disk and scan gates, then switches.
    /// The caller holds the plugin's lock.
    pub(crate) fn install_verified(
        &self,
        _held: &FileLock,
        bytes: &[u8],
        entries: &[Unpacked],
        verified: &Verified,
        source: Source,
    ) -> Result<Done, Refusal> {
        let manifest = &verified.manifest;
        let plugin_dir = self.root().join(&manifest.id);
        let unpacked =
            |e: io::Error| Refusal::new(Gate::Manifest, format!("could not unpack: {e}"));
        let staging =
            Staging(plugin_dir.join(format!(".staging-{}", random_hex(6).map_err(unpacked)?)));
        stage(&staging.0, entries, manifest).map_err(unpacked)?;

        if manifest.kind == Kind::Daemon && self.places.platform == "win32" {
            for f in payload(entries).filter(|f| needs_authenticode(&f.name)) {
                self.host
                    .authenticode(&self.places.env, &staging.0.join(&f.name))
                    .map_err(|reason| {
                        Refusal::new(Gate::Authenticode, format!("{}: {reason}", f.name))
                    })?;
            }
        }

        if let Some(flagged) = self.scan(entries) {
            return Err(Refusal::new(Gate::Scan, flagged));
        }

        // Every gate passed.
        let failed = |e: String| Refusal::new(Gate::Manifest, format!("install failed: {e}"));
        self.host.before_switch(&manifest.id).map_err(failed)?;
        self.switch(&plugin_dir, &staging.0, bytes, verified, source)
            .map_err(|e| failed(e.to_string()))?;

        // The install stands whatever the ledger says.
        if source == Source::Catalog {
            let recorded = self.lock_ledger().and_then(|_held| {
                ledger::record_install(
                    Recorded::from(manifest),
                    Some(bytes),
                    self.root(),
                    &RecordOptions::default(),
                )
            });
            match recorded {
                Ok(entry) => {
                    if let Some(skipped) = entry.backup_skipped {
                        self.log_attempt(&json!({
                            "action": "backup", "id": manifest.id, "version": manifest.version,
                            "ok": false, "reason": skipped,
                        }));
                    }
                }
                Err(e) => {
                    self.log_attempt(&json!({
                        "action": "ledger", "id": manifest.id, "version": manifest.version,
                        "ok": false,
                        "reason": format!("the install ledger could not be written: {e}"),
                    }));
                }
            }
        }
        Ok(Done {
            id: manifest.id.clone(),
            version: manifest.version.clone(),
            signed: verified.signed,
            key_id: verified.key_id.clone(),
        })
    }

    /// The first refusal of the scanner over every text file, `None` when all pass. A scanner that cannot run
    /// refuses.
    fn scan(&self, entries: &[Unpacked]) -> Option<String> {
        for f in payload(entries).filter(|f| is_scannable_text(&f.name, &f.data)) {
            let text = String::from_utf8_lossy(&f.data);
            for slice in scan_slices(&text) {
                let decision = match self.host.scan(slice) {
                    Ok(decision) => decision,
                    Err(e) => return Some(format!("scanner unavailable: {e}")),
                };
                if decision.block {
                    return Some(if is_scanner_unavailable(&decision.reason) {
                        format!("scanner unavailable: {}", decision.reason)
                    } else {
                        format!("{} flagged: {}", f.name, decision.reason)
                    });
                }
            }
        }
        None
    }

    /// Moves the staged version in and points `current.json` at it. A failure leaves the installed version.
    fn switch(
        &self,
        plugin_dir: &Path,
        staging: &Path,
        bytes: &[u8],
        verified: &Verified,
        source: Source,
    ) -> io::Result<()> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Pointer<'a> {
            id: &'a str,
            version: &'a str,
            installed_at: String,
            signed: bool,
            #[serde(skip_serializing_if = "Option::is_none")]
            key_id: Option<&'a str>,
            source: Source,
        }
        let manifest = &verified.manifest;
        let target = plugin_dir.join(&manifest.version);
        let displaced = if target.exists() {
            let aside = plugin_dir.join(format!(".old-{}", random_hex(6)?));
            fs::rename(&target, &aside)?;
            Some(aside)
        } else {
            None
        };
        if let Err(e) = fs::rename(staging, &target) {
            if let Some(aside) = &displaced {
                // The installed version goes back where the pointer names it.
                fs::rename(aside, &target)?;
            }
            return Err(e);
        }
        // A world keeps its signed package beside the version folder: Export gives exactly these bytes.
        let kept = (manifest.kind == Kind::World)
            .then(|| world_package_name(&manifest.id, &manifest.version));
        if let Some(kept) = &kept {
            let tmp = plugin_dir.join(format!(".package-{}.zip", random_hex(4)?));
            fs::write(&tmp, bytes)?;
            fs::rename(&tmp, plugin_dir.join(kept))?;
        }
        let pointer = Pointer {
            id: &manifest.id,
            version: &manifest.version,
            installed_at: now_iso(),
            signed: verified.signed,
            key_id: verified.key_id.as_deref(),
            source,
        };
        let tmp = plugin_dir.join(format!(".current-{}.json", random_hex(4)?));
        fs::write(&tmp, serde_json::to_string_pretty(&pointer)?)?;
        fs::rename(&tmp, plugin_dir.join("current.json"))?;
        // A world has no data folder.
        if manifest.kind != Kind::World {
            fs::create_dir_all(self.places.data_root.join(&manifest.id))?;
        }
        // Older versions and leftovers go; one in use on Windows goes with the next install.
        for entry in fs::read_dir(plugin_dir)?.flatten() {
            let name = entry.file_name();
            let keep = name == *manifest.version
                || name == "current.json"
                || kept.as_ref().is_some_and(|k| name == **k);
            if !keep {
                let _ = remove_all(&entry.path());
            }
        }
        Ok(())
    }

    // ── private install from a file ─────────────────────────────────────────────────────────────

    /// Every gate that needs no write: archive, manifest, hashes, signature, the private rules.
    fn inspect_bytes(&self, bytes: &[u8]) -> Result<Inspected, Refusal> {
        let entries = unpack(bytes)?;
        let id = declared_id(&entries).ok_or_else(no_id)?;
        let verified = verify_entries(&entries, &id, &self.trusted)?;
        let m = verified.manifest;
        let installed = read_installed(self.root(), &id);
        if let Some(problem) = private_plugin_problem(&m, installed.as_ref()) {
            return Err(Refusal::new(Gate::Private, problem));
        }
        Ok(Inspected {
            id,
            name: m.name,
            version: m.version,
            publisher: m.publisher,
            kind: m.kind,
            permissions: m.permissions,
            has_mcp: m.mcp.is_some(),
            signed: verified.signed,
            key_id: verified.key_id,
            sha256: sha256_hex(bytes),
            replaces: installed.map(|i| i.manifest.version),
        })
    }

    fn refuse_private(
        &self,
        source: &Path,
        started: Instant,
        action: &str,
        refusal: Refusal,
    ) -> Failed {
        let Refusal { gate, reason } = refusal;
        self.record_block(
            gate,
            format!(
                "private plugin file refused at the {} gate: {reason}",
                gate.as_str()
            ),
        );
        let log_path = self.log_attempt(&json!({
            "action": action, "source": source.to_string_lossy(), "ok": false,
            "gate": gate.as_str(), "reason": reason, "ms": elapsed_ms(started),
        }));
        Failed {
            gate,
            reason,
            log_path: Some(log_path),
        }
    }

    /// `inspectPluginFile`, step one of a private install: says what the file is, installing nothing.
    ///
    /// # Errors
    /// The gate that refused.
    pub fn inspect_file(&self, path: &Path) -> Result<Inspected, Failed> {
        let started = Instant::now();
        read_package_file(path)
            .map_err(|reason| Refusal::new(Gate::Private, reason))
            .and_then(|bytes| self.inspect_bytes(&bytes))
            .map_err(|refusal| self.refuse_private(path, started, "inspect-file", refusal))
    }

    /// `installPluginFile`, step two: installs exactly the reviewed file, as a private install.
    ///
    /// # Errors
    /// The gate that refused.
    pub fn install_file(&self, path: &Path, confirm: &Confirm) -> InstallResult {
        let started = Instant::now();
        let offered = confirm.offered_id.as_deref().filter(|o| !o.is_empty());
        let action = if offered.is_some() {
            "install-offered"
        } else {
            "install-file"
        };
        let done = self
            .install_reviewed(path, confirm, offered)
            .map_err(|refusal| self.refuse_private(path, started, action, refusal))?;
        self.log_attempt(&json!({
            "action": action, "source": path.to_string_lossy(), "ok": true, "id": done.id,
            "version": done.version, "signed": done.signed, "keyId": done.key_id,
            "ms": elapsed_ms(started),
        }));
        Ok(done)
    }

    fn install_reviewed(
        &self,
        path: &Path,
        confirm: &Confirm,
        offered: Option<&str>,
    ) -> Result<Done, Refusal> {
        let private = |reason: &str| Refusal::new(Gate::Private, reason);
        let bytes = read_package_file(path).map_err(|reason| private(&reason))?;
        if confirm.sha256.is_empty() || sha256_hex(&bytes) != confirm.sha256 {
            return Err(private(if offered.is_some() {
                "the package does not match this build's add-on index"
            } else {
                "the file changed after you reviewed it; choose it again"
            }));
        }
        let seen = self.inspect_bytes(&bytes)?;
        if let Some(offered) = offered {
            if seen.id != offered {
                return Err(Refusal::new(
                    Gate::Manifest,
                    format!(
                        "the package is \"{}\", not the offered add-on \"{offered}\"",
                        seen.id
                    ),
                ));
            }
            if !seen.signed {
                return Err(Refusal::new(
                    Gate::Signature,
                    "an offered add-on must be signed by TECHLEAD 187 LLC; this package is not",
                ));
            }
        }
        if !seen.signed && !confirm.accept_unsigned {
            return Err(Refusal::new(
                Gate::Signature,
                "an unsigned package installs only after you accept the unsigned warning",
            ));
        }
        let (entries, verified) = self.verify_bytes(&bytes, Some(&seen.id))?;
        let held = self.lock_plugin(&seen.id).map_err(|e| locked_out(&e))?;
        // Asked again under the lock: a store install may have arrived meanwhile.
        let installed = read_installed(self.root(), &seen.id);
        if let Some(problem) = private_plugin_problem(&verified.manifest, installed.as_ref()) {
            return Err(Refusal::new(Gate::Private, problem));
        }
        self.install_verified(&held, &bytes, &entries, &verified, Source::Private)
    }

    /// `installOfferedPlugin`: installs an add-on this build offers, pinned to the index's sha256, signed.
    ///
    /// # Errors
    /// The gate that refused.
    pub fn install_offered(&self, id: &str, dir: &Path) -> InstallResult {
        let Some(entry) = read_offered_addons(dir).into_iter().find(|a| a.id == id) else {
            let refusal = Refusal::new(
                Gate::Private,
                format!("\"{id}\" is not an add-on this build offers"),
            );
            return Err(self.refuse_private(
                &dir.join(ADDONS_INDEX).components().collect::<PathBuf>(),
                Instant::now(),
                "install-offered",
                refusal,
            ));
        };
        // Rebuilt from its parts, as `path.join` of the TypeScript engine writes it: one kind of separator on Windows,
        // however the folder was named.
        let file: PathBuf = dir.join(&entry.file).components().collect();
        self.install_file(
            &file,
            &Confirm {
                sha256: entry.sha256,
                accept_unsigned: false,
                offered_id: Some(entry.id),
            },
        )
    }

    /// `uninstallPlugin`, the user's: the ledger record and the backup go first, so that no start restores what
    /// was removed. The data folder stays with [`Data::Keep`]. The runtime stops the plugin before this.
    ///
    /// # Errors
    /// Why nothing, or not all, was removed.
    pub fn uninstall(&self, id: &str, data: Data) -> Result<(), String> {
        if !valid_id(id) {
            return Err("invalid plugin id".into());
        }
        let failed = |e: io::Error| format!("uninstall failed: {e}");
        let _held = self.lock_plugin(id).map_err(failed)?;
        let dir = self.root().join(id);
        let recorded = ledger::read_ledger(self.root()).get(id).is_some();
        if !dir.exists() && !recorded {
            return Err("that plugin is not installed".into());
        }
        self.lock_ledger()
            .and_then(|_held| ledger::forget_install(id, self.root()))
            .map_err(|e| {
                format!("uninstall failed: the install ledger could not be written: {e}")
            })?;
        remove_all(&dir).map_err(failed)?;
        if data == Data::Remove {
            remove_all(&self.places.data_root.join(id)).map_err(failed)?;
        }
        self.log_attempt(&json!({
            "action": "uninstall", "id": id, "keepData": data == Data::Keep, "ok": true,
        }));
        Ok(())
    }

    /// `readPluginLicense`: the installed LICENSE, capped.
    ///
    /// # Errors
    /// Why there is none.
    pub fn license(&self, id: &str) -> Result<License, &'static str> {
        let p = read_installed(self.root(), id).ok_or("that plugin is not installed")?;
        let unreadable = "the installed package has no readable LICENSE";
        let file = File::open(p.dir.join(PLUGIN_LICENSE)).map_err(|_| unreadable)?;
        // Three bytes per code unit hold the cap whatever the file is.
        let mut bytes = Vec::new();
        file.take(3 * 256 * 1024 + 4)
            .read_to_end(&mut bytes)
            .map_err(|_| unreadable)?;
        Ok(License {
            id: id.to_owned(),
            version: p.manifest.version,
            text: slice_utf16(&String::from_utf8_lossy(&bytes), LICENSE_UNITS).to_owned(),
        })
    }

    // ── Lucid Agent Worlds ──────────────────────────────────────────────────────────────────────

    /// `installWorldBytes`: installs a world from an imported file. It must be kind `world` and signed.
    /// `expect_id` (a restore) requires that world.
    ///
    /// # Errors
    /// The gate that refused.
    pub fn install_world_bytes(
        &self,
        bytes: &[u8],
        filename: &str,
        expect_id: Option<&str>,
    ) -> Result<InstalledWorld, Failed> {
        self.install_world(None, bytes, filename, expect_id)
    }

    /// [`Installer::install_world_bytes`] under a lock the caller holds, when it holds one.
    pub(crate) fn install_world(
        &self,
        held: Option<&FileLock>,
        bytes: &[u8],
        filename: &str,
        expect_id: Option<&str>,
    ) -> Result<InstalledWorld, Failed> {
        let started = Instant::now();
        let base = filename.rsplit(['/', '\\']).next().unwrap_or_default();
        let base = slice_utf16(base, 200);
        let source = format!("file:{}", if base.is_empty() { "(unnamed)" } else { base });
        let fail = |refusal: Refusal| {
            let Refusal { gate, reason } = refusal;
            self.record_block(
                gate,
                format!("world file refused at the {} gate: {reason}", gate.as_str()),
            );
            let log_path = self.log_attempt(&json!({
                "action": "install-world-file", "source": source, "ok": false,
                "gate": gate.as_str(), "reason": reason, "ms": elapsed_ms(started),
            }));
            Failed {
                gate,
                reason,
                log_path: Some(log_path),
            }
        };
        let manifest = |reason: &str| fail(Refusal::new(Gate::Manifest, reason));
        if !filename.to_ascii_lowercase().ends_with(".zip") {
            return Err(manifest("a world package is a .lplugin.zip file"));
        }
        if u64::try_from(bytes.len()).map_or(true, |n| n > MAX_DOWNLOAD_BYTES) {
            return Err(manifest(&format!(
                "package is over the {MAX_DOWNLOAD_BYTES}-byte limit"
            )));
        }
        if expect_id.is_some_and(|id| !valid_id(id)) {
            return Err(manifest("invalid plugin id"));
        }
        let (entries, verified) = self.verify_bytes(bytes, expect_id).map_err(&fail)?;
        if verified.manifest.kind != Kind::World {
            return Err(manifest("this package is not a Lucid Agent World"));
        }
        if !verified.signed {
            return Err(fail(Refusal::new(
                Gate::Signature,
                "a world must be signed by TECHLEAD 187 LLC; this package is not",
            )));
        }
        let own;
        let held = if let Some(held) = held {
            held
        } else {
            own = self
                .lock_plugin(&verified.manifest.id)
                .map_err(|e| fail(locked_out(&e)))?;
            &own
        };
        let done = self
            .install_verified(held, bytes, &entries, &verified, Source::Catalog)
            .map_err(&fail)?;
        let Some(world) = list_installed_worlds(self.root())
            .into_iter()
            .find(|w| w.id == done.id)
        else {
            return Err(manifest("the world installed but could not be read back"));
        };
        self.log_attempt(&json!({
            "action": "install-world-file", "source": source, "ok": true, "id": done.id,
            "version": done.version, "signed": done.signed, "keyId": done.key_id,
            "ms": elapsed_ms(started),
        }));
        Ok(world)
    }

    /// `exportWorld`: the kept signed package of an installed world, and its file name.
    ///
    /// # Errors
    /// Why there is none.
    pub fn export_world(&self, id: &str) -> Result<(Vec<u8>, String), &'static str> {
        let p = read_installed(self.root(), id)
            .filter(|p| p.manifest.kind == Kind::World)
            .ok_or("that world is not installed")?;
        let (id, version) = (&p.manifest.id, &p.manifest.version);
        let bytes = fs::read(world_package_path(self.root(), id, version))
            .map_err(|_| "the installed world has no kept package; reinstall it to export")?;
        Ok((bytes, world_package_name(id, version)))
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn locked_out(e: &io::Error) -> Refusal {
    Refusal::new(Gate::Manifest, format!("install failed: {e}"))
}

fn no_id() -> Refusal {
    Refusal::new(
        Gate::Manifest,
        format!("the package has no valid {PLUGIN_MANIFEST} id"),
    )
}

/// Every file of the archive, under the expansion cap.
fn unpack(bytes: &[u8]) -> Result<Vec<Unpacked>, Refusal> {
    read_all_zip_entries(bytes, MAX_EXPANDED_BYTES, None)
        .map_err(|e| Refusal::new(Gate::Manifest, format!("not a valid .lplugin.zip: {e}")))
}

/// Writes the package into the new folder `staging`. The paths passed [`verify_entries`].
fn stage(staging: &Path, entries: &[Unpacked], manifest: &Manifest) -> io::Result<()> {
    fs::create_dir_all(staging)?;
    for f in payload(entries) {
        let path = staging.join(&f.name);
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(path, &f.data)?;
    }
    fs::write(staging.join(PLUGIN_MANIFEST), manifest.canonical_bytes())?;
    if let Some(sig) = entries.iter().find(|e| e.name == PLUGIN_SIGNATURE) {
        fs::write(staging.join(PLUGIN_SIGNATURE), &sig.data)?;
    }
    Ok(())
}
