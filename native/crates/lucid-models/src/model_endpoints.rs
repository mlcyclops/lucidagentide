// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The reader of `lucid-model-endpoint` files, version 1 (`desktop/model_endpoints.ts`): another program leaves
//! `<home>/.omp/model_endpoints/<id>.json`, which says where a model is served, and the user adds it as a Local
//! Provider.
//!
//! Every program that may write that folder can put a file there, so nothing in it is believed:
//! - A kind or version this program does not know is refused, and so is a file that is not named after its id.
//! - A file holds no secret. The one key that may be named like one is `auth.credentialName`, which names a vault entry.
//! - An endpoint with a key that is not on this machine must be https.
//! - What the user is shown of a file has no control characters and a limited length.
//! - The folder and its files are never read through a link, and only so much of them is read.
//! - A file does not say where a key may go: adding an endpoint with a key always needs the user's word for the host
//!   and the vault entry, one without when the host is not on this machine or a private network. That it is an enclave
//!   is never taken from the file.

mod plan;

use std::fs::{self, OpenOptions};
use std::io::{self, Read as _};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::sync::LazyLock;

use lucid_vault::files::open_no_follow;
use regex::Regex;
use serde_json::{Value, json};
use url::Url;

use crate::js::trim;
use crate::local_providers::{LocalModelCompat, sanitize_model_compat};

pub use plan::{Plan, plan_model_endpoint};

/// The folder below the home folder.
pub const MAILBOX: [&str; 2] = [".omp", "model_endpoints"];
const MAX_ID: usize = 64;
const MAX_MODELS: usize = 100;
const MAX_MODEL_ID: usize = 200;
const MAX_CONTEXT_WINDOW: f64 = 100_000_000.0;
/// A larger file is none of these.
const MAX_BYTES: u64 = 256_000;
/// So many files are read; the others are counted.
const MAX_FILES: usize = 64;
/// So many names of the folder are looked at.
const MAX_DIR_ENTRIES: usize = 1024;
const MAX_BASE_URL: usize = 2048;
/// The longest reason or file name that is shown.
const MAX_REJECT_TEXT: usize = 160;
/// The longest part of a file that a reason quotes.
const MAX_ECHO: usize = 60;

static UNSHOWN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{C}").expect("a valid pattern"));

fn utf16(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `text` without the characters that are not to be seen, and at most `max` of the others.
fn display_text(text: &str, max: usize) -> String {
    let clean = UNSHOWN.replace_all(text, "");
    clean.chars().take(max).collect()
}

/// A field that is shown: trimmed and cut; `None` when it is empty or has a character that is not to be seen.
fn shown(of: &Value, key: &str, max: usize) -> Option<String> {
    let text = trim(of.get(key)?.as_str()?);
    (!text.is_empty() && !UNSHOWN.is_match(text)).then(|| display_text(text, max))
}

/// `String(value)`.
fn string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(all) => {
            let one = |v: &Value| {
                if v.is_null() {
                    String::new()
                } else {
                    string(v)
                }
            };
            all.iter().map(one).collect::<Vec<_>>().join(",")
        }
        Value::Object(_) => "[object Object]".to_owned(),
        // `1.0` is 1 there.
        Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), |n| n.to_string()),
        other => other.to_string(),
    }
}

/// A part of the file, quoted in a reason.
fn echo(value: Option<&Value>) -> String {
    let text = value.map_or_else(|| "undefined".to_owned(), string);
    display_text(&text, MAX_ECHO)
}

/// Whether the name of a key says that it holds a secret.
fn credential_like(key: &str) -> bool {
    const PARTS: [&str; 11] = [
        "secret",
        "password",
        "passwd",
        "passphrase",
        "apikey",
        "accesskey",
        "privatekey",
        "bearer",
        "credential",
        "authorization",
        "cookie",
    ];
    /// Where a word ends inside `camelCase` and `HTTPServer`.
    static CAMEL: LazyLock<[Regex; 2]> = LazyLock::new(|| {
        ["([a-z0-9])([A-Z])", "([A-Z]+)([A-Z][a-z])"]
            .map(|p| Regex::new(p).expect("a valid pattern"))
    });
    let mut plain = key.to_lowercase();
    plain.retain(|c| c.is_ascii_alphanumeric());
    if PARTS.iter().any(|part| plain.contains(part)) {
        return true;
    }
    let [lower, upper] = &*CAMEL;
    let words = lower.replace_all(key, "$1 $2");
    let words = upper.replace_all(&words, "$1 $2").to_lowercase();
    words
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| word == "token" || word == "private")
}

/// The path of the first key at any depth that names a secret.
fn secret_path(value: &Value, prefix: &str) -> Option<String> {
    match value {
        Value::Array(all) => all.iter().find_map(|v| secret_path(v, prefix)),
        Value::Object(members) => members.iter().find_map(|(key, below)| {
            let path = if prefix.is_empty() {
                key.clone()
            } else {
                format!("{prefix}.{key}")
            };
            let last = path.rsplit('.').next().unwrap_or_default();
            if path != "auth.credentialName" && credential_like(last) {
                return Some(path);
            }
            secret_path(below, &path)
        }),
        _ => None,
    }
}

/// Where a host is. Only an address and the exact name `localhost` count as near: a name can lead anywhere.
fn host_class(host: &str) -> &'static str {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host == "localhost" {
        return "loopback";
    }
    if let Ok(ip) = host.parse::<Ipv4Addr>() {
        return match ip {
            ip if ip.is_loopback() => "loopback",
            ip if ip.is_private() => "private",
            ip if ip.is_link_local() => "link-local",
            _ => "public",
        };
    }
    match host.parse::<Ipv6Addr>() {
        Ok(ip) if ip.is_loopback() => "loopback",
        Ok(ip) if ip.is_unique_local() => "private",
        Ok(ip) if ip.is_unicast_link_local() => "link-local",
        _ => "public",
    }
}

/// Runs of `a-z` and `0-9` joined by single hyphens, so that no two ids become one provider id.
fn is_id(id: &str) -> bool {
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    id.len() <= MAX_ID
        && id
            .split('-')
            .all(|run| !run.is_empty() && run.bytes().all(plain))
}

/// `/^[A-Z][A-Z0-9_]{2,63}$/`: the name of a vault entry.
fn is_credential_name(name: &str) -> bool {
    let plain = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_';
    (3..=64).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_uppercase())
        && name.bytes().all(plain)
}

fn is_header_name(name: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-';
    (1..=64).contains(&name.len()) && name.bytes().all(plain)
}

/// The compatibility settings of a model that omp takes.
fn compat(model: &Value) -> Option<Value> {
    let given = model.get("compat").map(LocalModelCompat::from_json);
    sanitize_model_compat(given.as_ref()).map(|c| c.to_json())
}

fn parse_model(raw: &Value) -> Option<Value> {
    let id = trim(raw.get("id")?.as_str()?);
    if id.is_empty() || utf16(id) > MAX_MODEL_ID || id.contains(',') || UNSHOWN.is_match(id) {
        return None;
    }
    let mut model = json!({ "id": id });
    if let Some(name) = shown(raw, "name", 120) {
        model["name"] = name.into();
    }
    let window = raw.get("contextWindow").filter(|w| {
        w.as_f64()
            .is_some_and(|n| n.fract() == 0.0 && n > 0.0 && n <= MAX_CONTEXT_WINDOW)
    });
    if let Some(window) = window {
        model["contextWindow"] = window.clone();
    }
    for key in ["reasoning", "supportsTools"] {
        if let Some(set @ Value::Bool(_)) = raw.get(key) {
            model[key] = set.clone();
        }
    }
    if let Some(compat) = compat(raw) {
        model["compat"] = compat;
    }
    Some(model)
}

/// The address of an endpoint, as it is stored, and what it was read as.
fn parse_base_url(raw: &Value) -> Result<(String, Url), String> {
    let text = raw.get("baseUrl").and_then(Value::as_str);
    let text = text.ok_or("baseUrl is required")?;
    if utf16(text) > MAX_BASE_URL {
        return Err(format!("baseUrl is longer than {MAX_BASE_URL} characters"));
    }
    let url = Url::parse(trim(text))
        .map_err(|_| format!("baseUrl does not parse ({})", echo(raw.get("baseUrl"))))?;
    if !["http", "https"].contains(&url.scheme()) {
        let scheme = display_text(&format!("{}:", url.scheme()), MAX_ECHO);
        return Err(format!("baseUrl must be http(s), got {scheme}"));
    }
    if !url.username().is_empty() || url.password().is_some_and(|p| !p.is_empty()) {
        return Err(
            "baseUrl must not embed credentials: secrets never travel in endpoint exports"
                .to_owned(),
        );
    }
    let path = url.path().trim_end_matches('/');
    let base = format!("{}{path}", url.origin().ascii_serialization());
    if base.len() > MAX_BASE_URL {
        return Err(format!(
            "baseUrl is longer than {MAX_BASE_URL} characters once normalized"
        ));
    }
    Ok((base, url))
}

fn parse_auth(raw: &Value, url: &Url, class: &str) -> Result<Value, String> {
    let auth = raw.get("auth").filter(|a| a.is_object());
    let auth = auth.ok_or("auth is required")?;
    let kind = auth.get("kind").and_then(Value::as_str);
    let kind = kind.filter(|k| ["none", "bearer", "apikey"].contains(k));
    let kind = kind.ok_or_else(|| format!("unsupported auth kind ({})", echo(auth.get("kind"))))?;
    let name = match auth.get("credentialName") {
        None => None,
        Some(name) => Some(name.as_str().filter(|n| is_credential_name(n)).ok_or(
            "auth.credentialName is not a vault name (expected an environment-variable shaped NAME, never the key itself)",
        )?),
    };
    if kind == "none" {
        return Ok(json!({ "kind": "none" }));
    }
    let name = name.ok_or_else(|| {
        format!("auth.kind is {kind} but auth.credentialName is missing: name the vault entry that holds the key")
    })?;
    if url.scheme() == "http" && class != "loopback" {
        return Err("a keyed endpoint off this machine must use https: the key would cross the network in clear text".to_owned());
    }
    let mut out = json!({ "kind": kind, "credentialName": name });
    if kind == "apikey"
        && let Some(header) = auth.get("headerName")
    {
        let header = header.as_str().filter(|h| is_header_name(h));
        out["headerName"] = header
            .ok_or("auth.headerName must be an HTTP header name")?
            .into();
    }
    Ok(out)
}

fn parse_models(raw: &Value) -> Result<Vec<Value>, String> {
    let listed = raw.get("models").and_then(Value::as_array);
    let listed = listed
        .filter(|m| !m.is_empty())
        .ok_or("models must list at least one model")?;
    let mut models: Vec<Value> = Vec::new();
    for model in listed.iter().take(MAX_MODELS) {
        let model = parse_model(model).ok_or("every model needs a usable id (non-empty, at most 200 chars, no commas or control characters)")?;
        if !models.iter().any(|m| m["id"] == model["id"]) {
            models.push(model);
        }
    }
    Ok(models)
}

/// The endpoint a file describes, or what is wrong with it (`parseModelEndpointConfig`).
///
/// # Errors
/// The first thing that does not fit, for the user.
pub fn parse_model_endpoint(raw: &Value) -> Result<Value, String> {
    if !raw.is_object() {
        return Err("not a JSON object".to_owned());
    }
    if let Some(path) = secret_path(raw, "") {
        return Err(format!(
            "refusing a config carrying a credential-like field (\"{}\"): secrets never travel in endpoint exports",
            display_text(&path, MAX_ECHO)
        ));
    }
    let text = |key| raw.get(key).and_then(Value::as_str);
    if text("kind") != Some("lucid-model-endpoint") {
        return Err("not a lucid-model-endpoint file".to_owned());
    }
    let version = raw.get("version");
    if version.and_then(Value::as_f64) != Some(1.0) {
        let named = version.map_or_else(|| "missing".to_owned(), |v| echo(Some(v)));
        return Err(format!(
            "unsupported version ({named}): this LUCID understands version 1"
        ));
    }
    let id = text("id").filter(|id| is_id(id)).ok_or(
        "id must be a 1-64 char lowercase slug (a-z and 0-9 runs joined by single hyphens)",
    )?;
    let label = shown(raw, "label", 80)
        .ok_or("label must be a non-empty string without control characters")?;
    if raw.get("api").is_some() && text("api") != Some("openai-completions") {
        return Err(format!(
            "unsupported api ({}): this LUCID speaks openai-completions",
            echo(raw.get("api"))
        ));
    }
    let (base_url, url) = parse_base_url(raw)?;
    let class = host_class(url.host_str().unwrap_or_default());
    if raw.get("zone").is_some() && !matches!(text("zone"), Some("internal" | "external")) {
        return Err("zone must be \"internal\" or \"external\"".to_owned());
    }
    // A public host is external whatever the file says.
    let external = class == "public" || text("zone") == Some("external");
    let auth = parse_auth(raw, &url, class)?;
    let models = parse_models(raw)?;
    let engine = text("engine").filter(|e| ["vllm", "llama.cpp"].contains(e));
    let mut config = json!({
        "kind": "lucid-model-endpoint",
        "version": 1,
        "id": id,
        "label": label,
        "engine": engine.unwrap_or("unknown"),
        "baseUrl": base_url,
        "zone": if external { "external" } else { "internal" },
        "auth": auth,
        "models": models,
    });
    if let Some(given) = raw.get("transport").filter(|t| t.is_object()) {
        let kind = given.get("kind").and_then(Value::as_str);
        let kind = kind.filter(|k| ["ssh-forward", "https-proxy"].contains(k));
        let mut transport = json!({ "kind": kind.unwrap_or("direct") });
        for (key, max) in [("command", 500), ("note", 300)] {
            if let Some(text) = shown(given, key, max) {
                transport[key] = text.into();
            }
        }
        config["transport"] = transport;
    }
    if let Some(at @ Value::Number(_)) = raw.get("exportedAt") {
        config["exportedAt"] = at.clone();
    }
    if let Some(source) = shown(raw, "source", 80) {
        config["source"] = source.into();
    }
    Ok(config)
}

/// What the folder holds.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct Scan {
    /// The endpoints that can be used, by file name.
    pub endpoints: Vec<Value>,
    /// The files that cannot, with the reason.
    pub rejects: Vec<(String, String)>,
    /// How many files were not read because there are too many.
    pub overflow: usize,
}

impl Scan {
    fn reject(&mut self, file: &str, reason: &str) {
        self.rejects.push((
            display_text(file, MAX_REJECT_TEXT),
            display_text(reason, MAX_REJECT_TEXT),
        ));
    }

    /// The JSON of the scan.
    pub fn to_json(&self) -> Value {
        let rejects: Vec<_> = self
            .rejects
            .iter()
            .map(|(file, reason)| json!({ "file": file, "reason": reason }))
            .collect();
        json!({ "endpoints": self.endpoints, "rejects": rejects, "overflow": self.overflow })
    }
}

/// The bytes of the regular file at `path`; the error is what the user is told.
fn read_file(path: &Path) -> Result<Vec<u8>, &'static str> {
    const UNREADABLE: &str = "unreadable or not JSON";
    const CHANGED: &str = "changed while it was read (no longer a regular file, or too large)";
    let meta = fs::symlink_metadata(path).map_err(|_| UNREADABLE)?;
    if !meta.is_file() {
        return Err("not a regular file (a link, folder or device is never read)");
    }
    if meta.len() > MAX_BYTES {
        return Err("too large to be an endpoint file");
    }
    let file = open_no_follow(path, OpenOptions::new().read(true)).map_err(|_| UNREADABLE)?;
    // Of what was opened, which need not be what was looked at.
    let meta = file.metadata().map_err(|_| UNREADABLE)?;
    if !meta.is_file() {
        return Err(CHANGED);
    }
    let mut bytes = Vec::new();
    let read = file.take(MAX_BYTES + 1).read_to_end(&mut bytes);
    let read = read.map_err(|_| UNREADABLE)?;
    if u64::try_from(read).unwrap_or(u64::MAX) > MAX_BYTES {
        return Err(CHANGED);
    }
    Ok(bytes)
}

/// Up to [`MAX_DIR_ENTRIES`] names in `dir`, and whether there are more.
fn names(dir: &Path) -> io::Result<(Vec<String>, bool)> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir)? {
        if names.len() == MAX_DIR_ENTRIES {
            return Ok((names, true));
        }
        names.push(entry?.file_name().to_string_lossy().into_owned());
    }
    Ok((names, false))
}

/// Reads the files in `dir` (`scanModelEndpointDir`). One that cannot be used does not keep the others from it.
pub fn scan_model_endpoints(dir: &Path) -> Scan {
    const FOLDER: &str = "model_endpoints";
    let mut scan = Scan::default();
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return scan;
    };
    if !meta.is_dir() {
        scan.reject(
            FOLDER,
            "the mailbox is not a plain folder (a link or junction is never followed)",
        );
        return scan;
    }
    let Ok((mut files, more)) = names(dir) else {
        return scan;
    };
    if more {
        scan.reject(FOLDER, &format!("the mailbox holds more than {MAX_DIR_ENTRIES} entries; only the first {MAX_DIR_ENTRIES} were listed"));
    }
    files.retain(|name| name.strip_suffix(".json").is_some());
    files.sort();
    scan.overflow = files.len().saturating_sub(MAX_FILES);
    files.truncate(MAX_FILES);
    for name in files {
        let bytes = read_file(&dir.join(&name)).map_err(str::to_owned);
        let raw = bytes.and_then(|bytes| {
            serde_json::from_slice(&bytes).map_err(|_| "unreadable or not JSON".to_owned())
        });
        let config = match raw.and_then(|raw| parse_model_endpoint(&raw)) {
            Ok(config) => config,
            Err(reason) => {
                scan.reject(&name, &reason);
                continue;
            }
        };
        let id = config["id"].as_str().unwrap_or_default();
        if name.strip_suffix(".json") == Some(id) {
            scan.endpoints.push(config);
        } else {
            let reason = format!("its id is {id}, so its file must be named {id}.json");
            scan.reject(&name, &reason);
        }
    }
    scan
}
