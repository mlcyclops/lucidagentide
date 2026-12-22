// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The build-time capability list (port of `desktop/build_capabilities.ts`, P-CAPS.1 / ADR-0829).
//!
//! Pure apart from the one per-process list; file reads are injected.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::Value;

use crate::jsnode::js_trim;

/// Closed set. A new name is a deliberate contract change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum BuildCapability {
    /// Wire name `github`.
    Github,
    /// Wire name `linear`.
    Linear,
    /// Wire name `phonePush`.
    PhonePush,
    /// Wire name `gitPush`.
    GitPush,
    /// Wire name `coordinator`.
    Coordinator,
    /// Wire name `worktreeSetup`.
    WorktreeSetup,
    /// Wire name `jobPrecheck`.
    JobPrecheck,
    /// Wire name `externalAgents`.
    ExternalAgents,
    /// Wire name `terminal`.
    Terminal,
    /// Wire name `remoteChanges`.
    RemoteChanges,
}

impl BuildCapability {
    /// The wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            BuildCapability::Github => "github",
            BuildCapability::Linear => "linear",
            BuildCapability::PhonePush => "phonePush",
            BuildCapability::GitPush => "gitPush",
            BuildCapability::Coordinator => "coordinator",
            BuildCapability::WorktreeSetup => "worktreeSetup",
            BuildCapability::JobPrecheck => "jobPrecheck",
            BuildCapability::ExternalAgents => "externalAgents",
            BuildCapability::Terminal => "terminal",
            BuildCapability::RemoteChanges => "remoteChanges",
        }
    }
}

/// Every capability, in the canonical order every resolved list is returned in.
pub const BUILD_CAPABILITY_NAMES: [BuildCapability; 10] = [
    BuildCapability::Github,
    BuildCapability::Linear,
    BuildCapability::PhonePush,
    BuildCapability::GitPush,
    BuildCapability::Coordinator,
    BuildCapability::WorktreeSetup,
    BuildCapability::JobPrecheck,
    BuildCapability::ExternalAgents,
    BuildCapability::Terminal,
    BuildCapability::RemoteChanges,
];

/// The package.json key a packaged build stamps its capability list under.
pub const BUILD_CAPABILITIES_PACKAGE_KEY: &str = "lucidBuildCapabilities";
/// The env var carrying the comma list (dev runs, and main's handoff to its engine).
pub const BUILD_CAPABILITIES_ENV: &str = "LUCID_BUILD_CAPABILITIES";

/// The largest asar header or loose package.json read (bytes).
const STAMP_READ_MAX: u64 = 64 * 1024 * 1024;

/// `STAMP_READ_MAX` as a JS Number (exactly representable); keep in sync.
const STAMP_READ_MAX_F64: f64 = 67_108_864.0;

type Env<'a> = Option<&'a HashMap<String, String>>;

/// Exact, case-sensitive, not trimmed.
pub fn is_build_capability(raw: &str) -> bool {
    BUILD_CAPABILITY_NAMES.iter().any(|c| c.as_str() == raw)
}

fn normalize_names<'a>(names: impl Iterator<Item = &'a str>) -> Vec<BuildCapability> {
    let wanted: Vec<&str> = names.map(js_trim).collect();
    BUILD_CAPABILITY_NAMES
        .iter()
        .copied()
        .filter(|c| wanted.contains(&c.as_str()))
        .collect()
}

/// An array of names to the canonical list. Anything that is not an array is none.
pub fn normalize_build_capabilities(raw: &Value) -> Vec<BuildCapability> {
    match raw {
        Value::Array(items) => normalize_names(items.iter().filter_map(Value::as_str)),
        _ => Vec::new(),
    }
}

/// A comma list (the env form) to the canonical list.
pub fn parse_build_capabilities_list(raw: Option<&str>) -> Vec<BuildCapability> {
    raw.map_or_else(Vec::new, |s| normalize_names(s.split(',')))
}

/// The packaged package.json text to its stamped list. Unreadable, malformed, a non-object, or a key
/// that is not an array all mean none.
pub fn packaged_build_capabilities(package_json_text: Option<&str>) -> Vec<BuildCapability> {
    let Some(text) = package_json_text else {
        return Vec::new();
    };
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(meta)) => meta
            .get(BUILD_CAPABILITIES_PACKAGE_KEY)
            .map_or_else(Vec::new, normalize_build_capabilities),
        _ => Vec::new(),
    }
}

/// Where main reads its list from (TS `BuildCapabilitySource`).
#[derive(Debug, Clone, Copy, Default)]
pub struct BuildCapabilitySource<'a> {
    /// Electron's `app.isPackaged`.
    pub packaged: bool,
    /// The packaged app's own package.json text; read only when packaged.
    pub package_json: Option<&'a str>,
    /// The process env; read only when NOT packaged.
    pub env: Env<'a>,
}

fn env_list(env: Env<'_>) -> Vec<BuildCapability> {
    parse_build_capabilities_list(
        env.and_then(|e| e.get(BUILD_CAPABILITIES_ENV))
            .map(String::as_str),
    )
}

/// Main's resolution: packaged reads only the stamped key, a dev run reads only the env var.
pub fn resolve_build_capabilities(src: &BuildCapabilitySource<'_>) -> Vec<BuildCapability> {
    if src.packaged {
        packaged_build_capabilities(src.package_json)
    } else {
        env_list(src.env)
    }
}

/// Main's handoff to its engine; an empty list is written as "".
pub fn engine_build_capabilities_env(caps: &[BuildCapability]) -> (&'static str, String) {
    let names: Vec<&str> = BUILD_CAPABILITY_NAMES
        .iter()
        .filter(|c| caps.contains(c))
        .map(|c| c.as_str())
        .collect();
    (BUILD_CAPABILITIES_ENV, names.join(","))
}

/// Reads up to `length` bytes of `path` from `offset` (fewer at the end of the file), or None.
pub type ReadRange<'a> = dyn Fn(&str, u64, u64) -> Option<Vec<u8>> + 'a;

/// JS `TextDecoder`: lossy UTF-8, one leading BOM stripped.
fn decode_text(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    s.strip_prefix('\u{FEFF}').unwrap_or(&s).to_string()
}

fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// JS truthiness of a JSON value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// JS `Number(string)` then the safe-integer test, as an exact integer.
fn offset_number(s: &str) -> Option<f64> {
    let n = crate::jsnode::js_number(s);
    (n.is_finite() && n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0).then_some(n)
}

/// The top-level package.json text inside an Electron asar archive (a size pickle, a header pickle holding
/// the JSON file table, then the file bytes at 8 + header size + offset). None for anything off.
///
/// Divergence: a negative `start` (TS would hand it to `read`) is None here.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "JS Number to integer with no std safe form: start and want are checked integral, non-negative and at most 2^53 first"
)]
pub fn package_json_from_asar(asar_path: &str, read: &ReadRange<'_>) -> Option<String> {
    let size = read(asar_path, 0, 8)?;
    if size.len() < 8 {
        return None;
    }
    let header_size32 = le32(&size, 4);
    let header_size = u64::from(header_size32);
    if le32(&size, 0) != 4 || !(8..=STAMP_READ_MAX).contains(&header_size) {
        return None;
    }
    let head = read(asar_path, 8, header_size)?;
    // A length beyond u64 cannot happen; saturating keeps the TS `<` compare.
    if u64::try_from(head.len()).unwrap_or(u64::MAX) < header_size {
        return None;
    }
    let str_len = u64::from(le32(&head, 4));
    if 8 + str_len > header_size {
        return None;
    }
    // 8 + str_len <= header_size <= 64 MiB, so it always fits a usize.
    let end = usize::try_from(8 + str_len).ok()?;
    let table: Value = serde_json::from_str(&decode_text(&head[8..end])).ok()?;
    let entry = table.get("files")?.get("package.json")?.as_object()?;
    if entry.get("unpacked").is_some_and(truthy) {
        return None;
    }
    let want = entry.get("size")?.as_f64()?;
    let offset = entry.get("offset")?.as_str()?;
    let start = 8.0 + f64::from(header_size32) + offset_number(offset)?;
    if start < 0.0 || start > 9_007_199_254_740_991.0 {
        return None;
    }
    // STAMP_READ_MAX (64 MiB) as a JS Number.
    if want < 0.0 || want > STAMP_READ_MAX_F64 || want.fract() != 0.0 {
        return None;
    }
    let want = want as u64;
    let body = read(asar_path, start as u64, want)?;
    // want is an exact integer here, so the integer compare equals TS `body.length === want`.
    (u64::try_from(body.len()).ok() == Some(want)).then(|| decode_text(&body))
}

/// The packaged app's own package.json under the resources folder: `app.asar`, else `app/package.json`.
pub fn stamped_package_json(resources_dir: &str, read: &ReadRange<'_>) -> Option<String> {
    if let Some(s) = package_json_from_asar(&format!("{resources_dir}/app.asar"), read) {
        return Some(s);
    }
    read(
        &format!("{resources_dir}/app/package.json"),
        0,
        STAMP_READ_MAX,
    )
    .map(|b| decode_text(&b))
}

/// The engine's resolution (PR #868 review item 2): a packaged engine keeps only the stamped names the
/// env also names, so the variable can narrow it, never widen it.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "signature mirrors the TS function"
)]
pub fn resolve_engine_build_capabilities(
    env: Env<'_>,
    packaged: bool,
    stamped: Option<&str>,
) -> Vec<BuildCapability> {
    let handed = env_list(env);
    if !packaged {
        return handed;
    }
    packaged_build_capabilities(stamped)
        .into_iter()
        .filter(|c| handed.contains(c))
        .collect()
}

// The one list this process runs with. Unset reads as none (fail closed).
static FIXED: OnceLock<Vec<BuildCapability>> = OnceLock::new();

/// Fix this process's list. The FIRST call wins; later calls get the fixed list back.
pub fn fix_build_capabilities(caps: &[BuildCapability]) -> &'static [BuildCapability] {
    FIXED.get_or_init(|| {
        BUILD_CAPABILITY_NAMES
            .iter()
            .copied()
            .filter(|c| caps.contains(c))
            .collect()
    })
}

/// This process's capabilities (empty until fixed).
pub fn build_capabilities() -> &'static [BuildCapability] {
    FIXED.get().map_or(&[], Vec::as_slice)
}

/// Is this capability built into this process?
pub fn has_build_capability(name: BuildCapability) -> bool {
    build_capabilities().contains(&name)
}
