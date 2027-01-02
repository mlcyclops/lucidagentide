// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `.lplugin` manifest (`lucid-plugin.json`, schema 1): the port of the validation and the canonical bytes
//! of `harness/plugins/package.ts`. Validation refuses with the TypeScript's reasons, in its order.

use std::collections::{BTreeMap, HashSet};

use lucid_session::util::{cmp_utf16, is_js_ws, js_num, js_trim, len_utf16};
use serde_json::{Map, Value};

/// The manifest's file name at the package root.
pub const PLUGIN_MANIFEST: &str = "lucid-plugin.json";
/// The signature's file name at the package root.
pub const PLUGIN_SIGNATURE: &str = "signature";
/// The license every package carries.
pub const PLUGIN_LICENSE: &str = "LICENSE";

/// The only permissions a schema-1 manifest may declare.
const PERMISSIONS: [&str; 3] = ["network:loopback", "network:internet", "fs:plugin-data"];
/// The CSP directives a web plugin may widen.
const CSP_DIRECTIVES: [&str; 3] = ["img-src", "media-src", "connect-src"];

/// What a plugin is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(clippy::exhaustive_enums, reason = "a new kind must be handled")]
pub enum Kind {
    /// Static pages the engine serves on their own origin.
    Web,
    /// A Node script the engine runs.
    Server,
    /// A native program.
    Daemon,
    /// A Lucid Agent World: an ES module the renderer imports.
    World,
}

impl Kind {
    /// The manifest's word.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Server => "server",
            Self::Daemon => "daemon",
            Self::World => "world",
        }
    }
}

/// Sold or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a new tier must be handled")]
pub enum Tier {
    /// Needs a signature.
    Premium,
    /// May be unsigned.
    Free,
}

impl Tier {
    /// The manifest's word.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Premium => "premium",
            Self::Free => "free",
        }
    }
}

/// Who it is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a new section must be handled")]
pub enum Section {
    /// Anyone.
    Civilian,
    /// Verified government access.
    Government,
}

impl Section {
    /// The manifest's word.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Civilian => "civilian",
            Self::Government => "government",
        }
    }
}

/// The entry point, per kind. Paths are safe package-relative paths with forward slashes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "one per kind")]
pub enum Entry {
    /// `web`.
    Web {
        /// The served folder.
        root: String,
        /// The first page, below `root`.
        index: String,
    },
    /// `server`.
    Server {
        /// The script.
        main: String,
        /// Starts with `/`.
        health_path: String,
    },
    /// `daemon`.
    Daemon {
        /// The program.
        exe: String,
        /// Its arguments.
        args: Vec<String>,
        /// Starts with `/`.
        health_path: String,
    },
    /// `world`.
    World {
        /// The `.js` module.
        module: String,
        /// `apiVersion` of the manifest, 1 to 1000.
        api_version: u16,
    },
}

/// The MCP server a plugin offers.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Mcp {
    /// `node`, or a file of the package.
    pub command: String,
    /// Its arguments.
    pub args: Vec<String>,
}

/// The https origins a web plugin adds to its policy. Empty when the manifest names none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the three directives")]
pub struct Csp {
    /// `img-src`.
    pub img_src: Vec<String>,
    /// `media-src`.
    pub media_src: Vec<String>,
    /// `connect-src`.
    pub connect_src: Vec<String>,
}

/// A validated manifest. [`Manifest::canonical_bytes`] covers every key the file has, the unknown ones too.
#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    /// Lowercase letters, digits and dashes.
    pub id: String,
    /// For the user.
    pub name: String,
    /// `MAJOR.MINOR.PATCH`.
    pub version: String,
    /// Who made it.
    pub publisher: String,
    /// The license's name.
    pub license: String,
    /// Premium or free.
    pub tier: Tier,
    /// Civilian or government.
    pub section: Section,
    /// What it is.
    pub kind: Kind,
    /// Its entry point.
    pub entry: Entry,
    /// Its MCP server.
    pub mcp: Option<Mcp>,
    /// It asks for LUCID's model (`ai.provider`).
    pub ai: bool,
    /// What it declares.
    pub permissions: Vec<String>,
    /// CSP widening.
    pub csp: Csp,
    /// Package-relative path to lowercase hex SHA-256. Empty only for a staged manifest.
    pub files: BTreeMap<String, String>,
    raw: Map<String, Value>,
}

impl Manifest {
    /// `canonicalPluginBytes`: the signed payload, the manifest with its keys sorted at every depth. Also the
    /// bytes of the installed manifest file.
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut out = String::new();
        stable_object(&self.raw, &mut out);
        out.into_bytes()
    }

    /// The manifest as the file has it, unknown keys included.
    pub fn raw(&self) -> &Map<String, Value> {
        &self.raw
    }

    /// The paths of `files` in the order JavaScript gives an object's keys.
    pub(crate) fn files_in_order(&self) -> Vec<&str> {
        self.raw
            .get("files")
            .and_then(Value::as_object)
            .map(|files| {
                js_entries(files)
                    .into_iter()
                    .map(|(k, _)| k.as_str())
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// A JavaScript object's `Object.entries` order: array-index keys ascending, then the rest as written.
fn js_entries(map: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let index = |k: &str| {
        k.parse::<u32>()
            .ok()
            .filter(|n| *n != u32::MAX && n.to_string() == k)
    };
    let mut entries: Vec<_> = map.iter().collect();
    // Stable: the others keep the order they were written in, after every index.
    entries.sort_by_key(|(k, _)| index(k).map_or((true, 0), |n| (false, n)));
    entries
}

/// `JSON.stringify` of a string.
fn quoted(s: &str) -> String {
    // Writing a `str` cannot fail.
    serde_json::to_string(s).unwrap_or_default()
}

fn stable_object(map: &Map<String, Value>, out: &mut String) {
    let mut keys: Vec<&String> = map.keys().collect();
    keys.sort_by(|a, b| cmp_utf16(a, b));
    out.push('{');
    for (n, key) in keys.into_iter().enumerate() {
        if n > 0 {
            out.push(',');
        }
        out.push_str(&quoted(key));
        out.push(':');
        if let Some(v) = map.get(key) {
            stable_value(v, out);
        }
    }
    out.push('}');
}

/// `stableStringify` of `harness/kb/pack.ts`.
fn stable_value(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        // A JavaScript number is a double, whatever the file wrote.
        Value::Number(n) => out.push_str(&js_num(n.as_f64().unwrap_or(0.0))),
        Value::String(s) => out.push_str(&quoted(s)),
        Value::Array(items) => {
            out.push('[');
            for (n, item) in items.iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                stable_value(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => stable_object(map, out),
    }
}

/// `safeRelPath`: a package-relative path with forward slashes only, that no system reads as anything else.
pub fn safe_rel_path(p: &str) -> bool {
    if p.is_empty() || len_utf16(p) > 400 || p.starts_with('/') {
        return false;
    }
    let forbidden = |c: char| {
        matches!(
            c,
            '\0'..='\u{1f}' | '\u{7f}' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
        )
    };
    if p.contains(forbidden) {
        return false;
    }
    p.split('/').all(|seg| {
        !seg.is_empty()
            && seg != "."
            && seg != ".."
            && !seg.ends_with('.')
            && !seg.ends_with(' ')
            && !windows_device(seg)
    })
}

/// `/^(con|prn|aux|nul|com[0-9]|lpt[0-9])(\..*)?$/i`.
fn windows_device(seg: &str) -> bool {
    let (stem, rest) = match seg.split_once('.') {
        Some((stem, rest)) => (stem, Some(rest)),
        None => (seg, None),
    };
    // `.` of a JavaScript pattern does not match a line separator.
    if rest.is_some_and(|r| r.contains(['\u{2028}', '\u{2029}'])) {
        return false;
    }
    let stem = stem.to_ascii_lowercase();
    match stem.as_bytes() {
        b"con" | b"prn" | b"aux" | b"nul" => true,
        [b'c', b'o', b'm', d] | [b'l', b'p', b't', d] => d.is_ascii_digit(),
        _ => false,
    }
}

/// `PLUGIN_ID_RE`: `[a-z0-9][a-z0-9-]{0,63}`.
pub fn valid_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    let first = |b: &u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    (1..=64).contains(&bytes.len())
        && bytes.first().is_some_and(first)
        && bytes.iter().all(|b| first(b) || *b == b'-')
}

/// `VERSION_RE`: `\d{1,6}\.\d{1,6}\.\d{1,6}(-[0-9A-Za-z.-]{1,40})?`.
pub(crate) fn valid_version(v: &str) -> bool {
    let (numbers, pre) = match v.split_once('-') {
        Some((numbers, pre)) => (numbers, Some(pre)),
        None => (v, None),
    };
    let number = |n: &str| (1..=6).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit());
    let mut parts = numbers.split('.');
    parts.next().is_some_and(number)
        && parts.next().is_some_and(number)
        && parts.next().is_some_and(number)
        && parts.next().is_none()
        && pre.is_none_or(|p| {
            (1..=40).contains(&p.len())
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        })
}

/// Lowercase hex SHA-256.
pub(crate) fn valid_sha(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A string that is not blank and at most 200 code units.
fn text(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?;
    (!js_trim(s).is_empty() && len_utf16(s) <= 200).then(|| s.to_owned())
}

fn str_array(v: &Value, max_items: usize, max_len: usize) -> Option<Vec<String>> {
    let items = v.as_array()?;
    if items.len() > max_items {
        return None;
    }
    items
        .iter()
        .map(|x| {
            x.as_str()
                .filter(|s| len_utf16(s) <= max_len && !s.contains('\0'))
                .map(str::to_owned)
        })
        .collect()
}

/// An exact https origin, the only CSP widening allowed.
fn https_origin(v: &Value) -> bool {
    let Some(v) = v.as_str() else { return false };
    url::Url::parse(v).is_ok_and(|u| {
        u.scheme() == "https"
            && u.origin().ascii_serialization() == v
            && u.username().is_empty()
            && u.password().is_none()
    })
}

fn health_path(v: Option<&Value>) -> Option<String> {
    let h = v?.as_str()?;
    (h.starts_with('/') && len_utf16(h) <= 200 && !h.contains(|c| is_js_ws(c) || c == '#'))
        .then(|| h.to_owned())
}

fn safe_path(v: Option<&Value>) -> Option<String> {
    v?.as_str().filter(|p| safe_rel_path(p)).map(str::to_owned)
}

/// Whether the `files` list must be there: it must at install, and a staged manifest has none yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the TS flag")]
pub enum Files {
    /// `requireFiles: true`.
    Required,
    /// `requireFiles: false`.
    Staged,
}

/// `validatePluginManifest`.
///
/// # Errors
/// The first problem, in the TypeScript's words.
pub fn validate(raw: Value, need: Files) -> Result<Manifest, String> {
    let bad = |reason: &str| Err(reason.to_owned());
    let Value::Object(map) = raw else {
        return bad("manifest is not a JSON object");
    };
    if map.get("schema").and_then(Value::as_f64) != Some(1.0) {
        return bad("schema must be 1");
    }
    let Some(id) = map
        .get("id")
        .and_then(Value::as_str)
        .filter(|i| valid_id(i))
    else {
        return bad("id must be lowercase letters, digits and dashes (max 64)");
    };
    let id = id.to_owned();
    let Some(name) = text(map.get("name")) else {
        return bad("name is required");
    };
    let Some(version) = map
        .get("version")
        .and_then(Value::as_str)
        .filter(|v| valid_version(v))
        .map(str::to_owned)
    else {
        return bad("version must be MAJOR.MINOR.PATCH");
    };
    let Some(publisher) = text(map.get("publisher")) else {
        return bad("publisher is required");
    };
    let Some(license) = text(map.get("license")) else {
        return bad("license is required");
    };
    let tier = match map.get("tier").and_then(Value::as_str) {
        Some("premium") => Tier::Premium,
        Some("free") => Tier::Free,
        _ => return bad("tier must be premium or free"),
    };
    let section = match map.get("section").and_then(Value::as_str) {
        Some("civilian") => Section::Civilian,
        Some("government") => Section::Government,
        _ => return bad("section must be civilian or government"),
    };
    let kind = match map.get("kind").and_then(Value::as_str) {
        Some("web") => Kind::Web,
        Some("server") => Kind::Server,
        Some("daemon") => Kind::Daemon,
        Some("world") => Kind::World,
        _ => return bad("kind must be web, server, daemon or world"),
    };
    let Some(entry_map) = map.get("entry").and_then(Value::as_object) else {
        return bad("entry is required");
    };
    let (entry, entry_file) = entry(kind, entry_map, &map)?;
    let mut entry_files = vec![entry_file];
    let mcp = map.get("mcp").map(mcp).transpose()?;
    entry_files.extend(
        mcp.iter()
            .filter(|m| m.command != "node")
            .map(|m| m.command.clone()),
    );
    let ai = ai(map.get("ai"))?;
    let permissions = permissions(map.get("permissions"))?;
    let csp = match map.get("csp") {
        None => Csp::default(),
        Some(v) => csp(kind, v, &permissions)?,
    };
    let files = match need {
        Files::Required => files(&map, &entry_files)?,
        Files::Staged => map
            .get("files")
            .and_then(Value::as_object)
            .map(|files| {
                files
                    .iter()
                    .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned())))
                    .collect()
            })
            .unwrap_or_default(),
    };
    Ok(Manifest {
        id,
        name,
        version,
        publisher,
        license,
        tier,
        section,
        kind,
        entry,
        mcp,
        ai,
        permissions,
        csp,
        files,
        raw: map,
    })
}

fn mcp(v: &Value) -> Result<Mcp, String> {
    let bad = |reason: &str| Err(reason.to_owned());
    let Some(server) = v.as_object() else {
        return bad("mcp must be an object");
    };
    let Some(command) = server
        .get("command")
        .and_then(Value::as_str)
        .filter(|c| *c == "node" || safe_rel_path(c))
    else {
        return bad(r#"mcp.command must be "node" or a relative path inside the package"#);
    };
    let args = match server.get("args") {
        None => Vec::new(),
        Some(a) => match str_array(a, 64, 1024) {
            Some(args) => args,
            None => return bad("mcp.args must be an array of strings"),
        },
    };
    Ok(Mcp {
        command: command.to_owned(),
        args,
    })
}

/// Whether `ai` is there, which must be exactly the LUCID provider.
fn ai(v: Option<&Value>) -> Result<bool, String> {
    let Some(v) = v else { return Ok(false) };
    let exact = v.as_object().is_some_and(|a| {
        a.len() == 1 && a.get("provider").and_then(Value::as_str) == Some("lucid")
    });
    if exact {
        Ok(true)
    } else {
        Err(r#"ai, when present, must be { "provider": "lucid" }"#.to_owned())
    }
}

fn permissions(v: Option<&Value>) -> Result<Vec<String>, String> {
    let known: Option<Vec<String>> = match v {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(v) => v.as_array().and_then(|items| {
            items
                .iter()
                .map(|p| {
                    p.as_str()
                        .filter(|p| PERMISSIONS.contains(p))
                        .map(str::to_owned)
                })
                .collect()
        }),
    };
    known.ok_or_else(|| format!("permissions may only contain {}", PERMISSIONS.join(", ")))
}

/// The entry of `kind`, and the file it names.
fn entry(
    kind: Kind,
    e: &Map<String, Value>,
    m: &Map<String, Value>,
) -> Result<(Entry, String), String> {
    let bad = |reason: &str| Err(reason.to_owned());
    Ok(match kind {
        Kind::Web => {
            let Some(root) = safe_path(e.get("root")) else {
                return bad("entry.root must be a safe relative folder");
            };
            let Some(index) = safe_path(e.get("index")) else {
                return bad("entry.index must be a safe relative path");
            };
            let file = format!("{root}/{index}");
            (Entry::Web { root, index }, file)
        }
        Kind::Server => {
            let Some(main) = safe_path(e.get("main")) else {
                return bad("entry.main must be a safe relative path");
            };
            let Some(health_path) = health_path(e.get("healthPath")) else {
                return bad("entry.healthPath must be a path starting with /");
            };
            let file = main.clone();
            (Entry::Server { main, health_path }, file)
        }
        Kind::World => {
            let Some(module) = safe_path(e.get("module")).filter(|p| {
                // `endsWith(".js")`, which is exact about case.
                p.strip_suffix(".js").is_some()
            }) else {
                return bad("entry.module must be a safe relative path to a .js file");
            };
            if m.contains_key("mcp") {
                return bad("a world has no mcp server");
            }
            if m.contains_key("ai") {
                return bad("a world has no ai provider");
            }
            if m.get("permissions")
                .is_some_and(|p| !p.as_array().is_some_and(Vec::is_empty))
            {
                return bad("a world declares no permissions (no network:* or fs:*)");
            }
            if m.contains_key("csp") {
                return bad("a world has no csp");
            }
            let Some(api_version) = m
                .get("apiVersion")
                .and_then(Value::as_f64)
                .filter(|v| v.fract() == 0.0 && (1.0..=1000.0).contains(v))
                .and_then(|v| js_num(v).parse().ok())
            else {
                return bad(
                    "a world needs apiVersion, a positive integer (desktop/renderer/viz_world_api.ts WORLD_API_VERSION)",
                );
            };
            let file = module.clone();
            (
                Entry::World {
                    module,
                    api_version,
                },
                file,
            )
        }
        Kind::Daemon => {
            let Some(exe) = safe_path(e.get("exe")) else {
                return bad("entry.exe must be a safe relative path");
            };
            let args = match e.get("args") {
                None => Vec::new(),
                Some(a) => match str_array(a, 64, 1024) {
                    Some(args) => args,
                    None => return bad("entry.args must be an array of strings"),
                },
            };
            let Some(health_path) = health_path(e.get("healthPath")) else {
                return bad("entry.healthPath must be a path starting with /");
            };
            let file = exe.clone();
            (
                Entry::Daemon {
                    exe,
                    args,
                    health_path,
                },
                file,
            )
        }
    })
}

fn csp(kind: Kind, v: &Value, permissions: &[String]) -> Result<Csp, String> {
    if kind != Kind::Web {
        return Err("csp applies to web plugins only".to_owned());
    }
    let Some(map) = v.as_object() else {
        return Err("csp must be an object".to_owned());
    };
    let mut csp = Csp::default();
    for (k, v) in js_entries(map) {
        let list = match k.as_str() {
            "img-src" => &mut csp.img_src,
            "media-src" => &mut csp.media_src,
            "connect-src" => &mut csp.connect_src,
            _ => return Err(format!("csp may only widen {}", CSP_DIRECTIVES.join(", "))),
        };
        let Some(origins) = v
            .as_array()
            .filter(|v| v.len() <= 16 && v.iter().all(https_origin))
        else {
            return Err(format!("csp.{k} must list exact https origins"));
        };
        list.extend(origins.iter().filter_map(Value::as_str).map(str::to_owned));
    }
    if !map.is_empty() && !permissions.iter().any(|p| p == "network:internet") {
        return Err(r#"csp origins require the "network:internet" permission"#.to_owned());
    }
    Ok(csp)
}

fn files(
    m: &Map<String, Value>,
    entry_files: &[String],
) -> Result<BTreeMap<String, String>, String> {
    let Some(listed) = m.get("files").and_then(Value::as_object) else {
        return Err("files is missing (the package was not built by tools/build_plugin.ts)".into());
    };
    let mut lower = HashSet::new();
    let mut files = BTreeMap::new();
    for (p, h) in js_entries(listed) {
        if !safe_rel_path(p) {
            return Err(format!("unsafe path in files: {}", quoted(p)));
        }
        if p == PLUGIN_MANIFEST || p == PLUGIN_SIGNATURE {
            return Err(format!("files must not list {p}"));
        }
        let Some(h) = h.as_str().filter(|h| valid_sha(h)) else {
            return Err(format!("files[\"{p}\"] is not a sha256"));
        };
        if !lower.insert(p.to_lowercase()) {
            return Err(format!("files lists {p} twice (case-insensitively)"));
        }
        files.insert(p.clone(), h.to_owned());
    }
    if !files.contains_key(PLUGIN_LICENSE) {
        return Err("the package has no LICENSE".into());
    }
    if let Some(f) = entry_files.iter().find(|f| !files.contains_key(*f)) {
        return Err(format!("entry file {f} is not in the package"));
    }
    Ok(files)
}
