// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/managed_config.ts`: the admin-placed, read-only policy (machine file, `LUCID_MANAGED_CONFIG`,
//! Windows Group Policy) and the clamp and lock helpers every decision point calls. The policy stays the parsed
//! JSON it was, and each helper reads it with the TS rules (truthiness, literal comparisons), so an admin's file
//! means the same thing to both engines. Where the TS would throw on a value of the wrong type, the helper here
//! refuses. LUCID never writes the file.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, OnceLock};

use lucid_attach::attach_kinds::ATTACH_LIMITS;
use lucid_base::mcp_catalog::{McpCatalogEntry, normalize_org_catalog};
use regex::Regex;

use crate::fsread::{FileRead, read_policy};
use crate::json::TOO_DEEP;
use crate::json::Value;
use crate::jsutil::{WS_CLASS, js_num_to_string, js_to_number, js_trim};
use crate::lockdown_route::{strip_brackets, url_parts};

// ---- the policy value ---------------------------------------------------------------------------

/// A policy: a JSON object, or a JSON array (which the TS also adopts from a file, and which then counts as
/// managed while every key reads as absent). `Debug` prints the key names only: a policy may hold tokens.
#[derive(Clone, PartialEq)]
pub struct ManagedConfig(Value);

impl fmt::Debug for ManagedConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let keys: Vec<&str> = match &self.0 {
            Value::Object(m) => m.iter().map(|(k, _)| k.as_str()).collect(),
            _ => Vec::new(),
        };
        f.debug_struct("ManagedConfig")
            .field("keys", &keys)
            .finish_non_exhaustive()
    }
}

impl ManagedConfig {
    /// Wraps a parsed value; `None` unless it is an object or an array.
    pub fn from_value(v: Value) -> Option<Self> {
        matches!(v, Value::Object(_) | Value::Array(_)).then_some(Self(v))
    }

    /// Parses policy text like `JSON.parse` (a byte order mark is an error there too).
    pub fn parse(text: &str) -> Option<Self> {
        Self::from_value(Value::parse(text).ok()?)
    }

    /// The value at a key path, e.g. `["security", "exec"]`; `Some(Value::Null)` for an explicit null.
    pub fn get(&self, path: &[&str]) -> Option<&Value> {
        path.iter().try_fold(&self.0, |v, key| v.get(key))
    }

    /// `orgName`, as a template string would print it; `None` when absent or null.
    pub fn org_name(&self) -> Option<String> {
        self.get(&["orgName"])
            .filter(|v| !matches!(v, Value::Null))
            .map(js_string)
    }

    fn org_or_default(&self) -> String {
        self.org_name()
            .unwrap_or_else(|| "your organization".to_owned())
    }

    /// `security.exec`, or `None` when the section is absent or falsy.
    pub fn exec_policy(&self) -> Option<ManagedExecPolicy> {
        let s = self
            .get(&["security", "exec"])
            .filter(|v| truthy(Some(v)))?;
        Some(ManagedExecPolicy {
            max_auto_tier: s.get("maxAutoTier").and_then(RiskTier::from_value),
            disable_danger_mode: truthy(s.get("disableDangerMode")),
            denylist: PolicyList::from_value(s.get("denylist")),
            require_isolation: truthy(s.get("requireIsolation")),
            lock: truthy(s.get("lock")),
        })
    }

    /// `security.egress`, or `None` when the section is absent or falsy.
    pub fn egress_policy(&self) -> Option<ManagedEgressPolicy> {
        let s = self
            .get(&["security", "egress"])
            .filter(|v| truthy(Some(v)))?;
        Some(ManagedEgressPolicy {
            allowed_hosts: PolicyList::from_value(s.get("allowedHosts")),
            denied_hosts: PolicyList::from_value(s.get("deniedHosts")),
            disable_danger_mode: truthy(s.get("disableDangerMode")),
            lock: truthy(s.get("lock")),
        })
    }

    /// `security.loop.maxAutoTier`, when it names a tier.
    pub fn loop_max_auto_tier(&self) -> Option<RiskTier> {
        self.get(&["security", "loop", "maxAutoTier"])
            .and_then(RiskTier::from_value)
    }
}

/// JS truthiness; absent is falsy.
pub(crate) fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => *n != 0.0 && !n.is_nan(),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

/// `String(v)`.
fn js_string(v: &Value) -> String {
    match v {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => js_num_to_string(*n),
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .map(|x| match x {
                Value::Null => String::new(),
                x => js_string(x),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

// ---- types --------------------------------------------------------------------------------------

/// The graded exec risk ladder (ADR-0067), ordered: higher is riskier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum RiskTier {
    /// Read only.
    T0,
    /// Local mutation.
    T1,
    /// Reaches out.
    T2,
    /// Destructive.
    T3,
    /// Catastrophic.
    T4,
}

impl RiskTier {
    /// Every tier, lowest first.
    pub const ALL: [Self; 5] = [Self::T0, Self::T1, Self::T2, Self::T3, Self::T4];

    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::T0 => "T0",
            Self::T1 => "T1",
            Self::T2 => "T2",
            Self::T3 => "T3",
            Self::T4 => "T4",
        }
    }

    /// The tier spelled `s` (`isRiskTier`); `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_str() == s)
    }

    /// The tier a JSON value names.
    pub fn from_value(v: &Value) -> Option<Self> {
        v.as_str().and_then(Self::parse)
    }
}

/// A list key of the policy.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "every shape a list key can take")]
pub enum PolicyList {
    /// Absent or null.
    #[default]
    Unset,
    /// An array of strings.
    Strings(Vec<String>),
    /// Anything else. The TS throws on it; every check that reads it refuses.
    Malformed,
}

impl PolicyList {
    /// Classifies the value of a list key.
    pub fn from_value(v: Option<&Value>) -> Self {
        match v {
            None | Some(Value::Null) => Self::Unset,
            Some(Value::Array(a)) => a
                .iter()
                .map(|x| x.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
                .map_or(Self::Malformed, Self::Strings),
            Some(_) => Self::Malformed,
        }
    }
}

/// `security.exec` (`ManagedExecPolicy`).
#[derive(Debug, Clone, Default, PartialEq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain data mirrored from the TS interface"
)]
pub struct ManagedExecPolicy {
    /// Highest tier that may auto-run.
    pub max_auto_tier: Option<RiskTier>,
    /// Forbids allow-all.
    pub disable_danger_mode: bool,
    /// Programs that may never auto-run.
    pub denylist: PolicyList,
    /// Exec needs runtime isolation.
    pub require_isolation: bool,
    /// Locks the UI controls.
    pub lock: bool,
}

/// `security.egress` (`ManagedEgressPolicy`).
#[derive(Debug, Clone, Default, PartialEq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain data mirrored from the TS interface"
)]
pub struct ManagedEgressPolicy {
    /// When set and non-empty, the only hosts that may auto-allow.
    pub allowed_hosts: PolicyList,
    /// Hosts that may never auto-allow.
    pub denied_hosts: PolicyList,
    /// Forbids allow-all.
    pub disable_danger_mode: bool,
    /// Locks the UI controls.
    pub lock: bool,
}

// ---- reading the sources ------------------------------------------------------------------------

/// The Group Policy key.
pub const GPO_KEY: &str = r"HKLM\Software\Policies\LucidAgentIDE";

/// The two policy files.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "built field by field by callers and tests"
)]
pub struct PolicyPaths {
    /// `LUCID_MANAGED_CONFIG`, when set and not empty.
    pub env: Option<PathBuf>,
    /// The admin-only machine file.
    pub machine: PathBuf,
}

impl PolicyPaths {
    /// The paths of this process.
    pub fn from_process() -> Self {
        Self {
            env: std::env::var_os("LUCID_MANAGED_CONFIG")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            machine: machine_policy_path(),
        }
    }
}

#[cfg(windows)]
fn machine_policy_path() -> PathBuf {
    std::env::var_os("ProgramData")
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from)
        .join("LucidAgentIDE")
        .join("managed-config.json")
}

#[cfg(not(windows))]
fn machine_policy_path() -> PathBuf {
    PathBuf::from(if cfg!(target_os = "macos") {
        "/Library/Application Support/LucidAgentIDE/managed-config.json"
    } else {
        "/etc/lucidagentide/managed-config.json"
    })
}

/// What the Group Policy registry holds (nothing off Windows).
#[derive(Debug, Clone, Default)]
#[expect(
    clippy::exhaustive_structs,
    reason = "built field by field by callers and tests"
)]
pub struct RegistryPolicy {
    /// The parsed policy.
    pub config: Option<ManagedConfig>,
    /// The `Json` value is present and is not a JSON object.
    pub damaged: bool,
}

impl RegistryPolicy {
    /// Reads `reg query <key> /s` output.
    pub fn from_output(output: &str) -> Self {
        Self {
            config: parse_registry_policy(output),
            damaged: registry_json_damaged(output),
        }
    }
}

/// Runs `cmd` and returns its stdout when it exits successfully within `timeout` having written at most `cap`
/// bytes; anything else is `None`.
#[cfg(any(windows, test))]
fn run_bounded(
    mut cmd: std::process::Command,
    cap: u64,
    timeout: std::time::Duration,
) -> Option<Vec<u8>> {
    use std::io::Read;
    use std::process::Stdio;

    let start = std::time::Instant::now();
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = stdout.take(cap.saturating_add(1)).read_to_end(&mut bytes);
        // The receiver is gone when the deadline passed; nothing to report then.
        let _ = send.send(read.ok().map(|_| bytes));
    });
    let bytes = receive.recv_timeout(timeout).ok().flatten();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return bytes.filter(|b| {
                    status.success() && u64::try_from(b.len()).is_ok_and(|n| n <= cap)
                });
            }
            Ok(None) if start.elapsed() < timeout => {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            _ => {
                // Already past the deadline or unwaitable; the result is `None` either way.
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Any failure (no key, a timeout, too much output) is unmanaged, as in the TS.
#[cfg(windows)]
fn read_registry() -> RegistryPolicy {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let env: std::collections::HashMap<String, String> = std::env::vars_os()
        .filter(|(k, _)| k.eq_ignore_ascii_case("SystemRoot"))
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    let mut cmd = std::process::Command::new(lucid_base::exe_path::system32_exe("reg.exe", &env));
    cmd.args(["query", GPO_KEY, "/s"])
        .creation_flags(CREATE_NO_WINDOW);
    run_bounded(cmd, 1 << 20, std::time::Duration::from_secs(4))
        .map(|out| RegistryPolicy::from_output(&String::from_utf8_lossy(&out)))
        .unwrap_or_default()
}

#[cfg(not(windows))]
fn read_registry() -> RegistryPolicy {
    RegistryPolicy::default()
}

/// The registry is read once per process.
fn registry_policy() -> &'static RegistryPolicy {
    static REGISTRY: OnceLock<RegistryPolicy> = OnceLock::new();
    REGISTRY.get_or_init(read_registry)
}

/// The effective policy and where it came from.
#[derive(Debug, Clone, Default)]
#[expect(
    clippy::exhaustive_structs,
    reason = "the TS `{ config, path }` result"
)]
pub struct LoadedPolicy {
    /// `None` when unmanaged.
    pub config: Option<ManagedConfig>,
    /// The policy file, else the registry key, else `None`.
    pub path: Option<PathBuf>,
}

/// Stands in for a trusted policy that is there but too large or too deep to evaluate: every knob at its
/// strictest, so what it asked for is never dropped. A list given as `true` is [`PolicyList::Malformed`], which
/// refuses wherever it is read.
const MOST_RESTRICTIVE: &str = r#"{
  "asksageOnly": true,
  "updateChannel": "managed",
  "browserRelay": "off",
  "attribution": { "allowedEmailDomains": true },
  "workspaceRoots": ["/lucid-policy-unusable"],
  "models": { "allowed": true, "denied": true, "asksageOnly": true, "lock": true },
  "security": {
    "exec": { "maxAutoTier": "T0", "disableDangerMode": true, "denylist": true, "requireIsolation": true, "lock": true },
    "egress": { "allowedHosts": true, "deniedHosts": true, "disableDangerMode": true, "lock": true },
    "loop": { "maxAutoTier": "T0", "lock": true },
    "crypto": { "requireFips": true },
    "sandbox": { "allowUserOff": false, "lockUserFolders": true },
    "attachments": { "enabled": false }
  },
  "collab": { "allowServe": false, "allowedRelays": [""], "lock": true },
  "jobs": { "enabled": false, "maxAutoTier": "T0", "maxArmed": 0, "lock": true },
  "fleet": { "maxLanes": 0 },
  "features": { "agentNames": false }
}"#;

fn most_restrictive() -> Option<ManagedConfig> {
    ManagedConfig::parse(MOST_RESTRICTIVE)
}

/// Trusted policy text as a policy; text nested too deep to parse is [`MOST_RESTRICTIVE`].
fn parse_policy(text: &str) -> Option<ManagedConfig> {
    match Value::parse(text) {
        Ok(v) => ManagedConfig::from_value(v),
        Err(e) if e == TOO_DEEP => most_restrictive(),
        Err(_) => None,
    }
}

/// The first policy file that exists, only admins may write, and holds a JSON object or array, or is too large or
/// too deep to evaluate ([`MOST_RESTRICTIVE`]). Any other unusable one is skipped (run unmanaged rather than lock
/// users out; see [`policy_damaged`]).
fn file_policy(paths: &PolicyPaths) -> Option<(ManagedConfig, &Path)> {
    paths.env.iter().chain([&paths.machine]).find_map(|p| {
        let config = match read_policy(p) {
            FileRead::Text {
                text,
                writable_by_others: false,
            } => parse_policy(&text),
            FileRead::TooBig {
                writable_by_others: false,
            } => most_restrictive(),
            _ => None,
        };
        config.map(|c| (c, p.as_path()))
    })
}

/// The registry policy merged under the file policy (the file wins per leaf), ADR-0068.
pub fn load_managed_config(paths: &PolicyPaths, registry: &RegistryPolicy) -> LoadedPolicy {
    let (file, path) = match file_policy(paths) {
        Some((config, path)) => (Some(config), Some(path.to_path_buf())),
        None => (None, None),
    };
    let path = path.or_else(|| registry.config.as_ref().map(|_| PathBuf::from(GPO_KEY)));
    LoadedPolicy {
        config: merge_managed(registry.config.clone(), file),
        path,
    }
}

/// [`load_managed_config`] over this process's sources, read once (`managedConfig`).
pub fn managed_config() -> &'static LoadedPolicy {
    static CONFIG: OnceLock<LoadedPolicy> = OnceLock::new();
    CONFIG.get_or_init(|| load_managed_config(&PolicyPaths::from_process(), registry_policy()))
}

/// One policy file parsed on its own, objects only, no trust or precedence rule.
fn parse_object(text: &str) -> Option<ManagedConfig> {
    ManagedConfig::parse(text).filter(|c| c.0.is_object())
}

/// The policy source that is present but cannot be used, or `None`: a file that is unreadable, not a JSON object,
/// or writable by non-admins, or a GPO `Json` value that is not an object. A caller that refuses under a managed
/// policy must not read "damaged" as "unmanaged" (ADR-0783).
pub fn policy_damaged(paths: &PolicyPaths, registry: &RegistryPolicy) -> Option<PathBuf> {
    let damaged = |p: &&PathBuf| match read_policy(p) {
        FileRead::Absent => false,
        FileRead::Unusable | FileRead::TooBig { .. } => true,
        FileRead::Text {
            text,
            writable_by_others,
        } => writable_by_others || parse_object(&text).is_none(),
    };
    paths
        .env
        .iter()
        .chain([&paths.machine])
        .find(damaged)
        .cloned()
        .or_else(|| {
            registry
                .damaged
                .then(|| PathBuf::from(format!(r"{GPO_KEY}\Json")))
        })
}

/// [`policy_damaged`] over this process's sources; files are read on every call (`managedPolicyDamaged`).
pub fn managed_policy_damaged() -> Option<PathBuf> {
    policy_damaged(&PolicyPaths::from_process(), registry_policy())
}

/// The sources `requireFips` is read from, each on its own.
#[derive(Debug, Clone, Copy, Default)]
#[expect(
    clippy::exhaustive_structs,
    reason = "the TS `FipsPolicySources` object"
)]
pub struct FipsPolicySources<'a> {
    /// Group Policy.
    pub registry: Option<&'a ManagedConfig>,
    /// The machine file.
    pub machine_file: Option<&'a ManagedConfig>,
    /// The `LUCID_MANAGED_CONFIG` file.
    pub env_file: Option<&'a ManagedConfig>,
}

/// The sources that require a FIPS 140-validated module: an OR, so no source can turn off another's mandate.
pub fn require_fips_from(s: &FipsPolicySources<'_>) -> Vec<String> {
    [
        (s.registry, format!(r"GPO {GPO_KEY}\CryptoRequireFips")),
        (
            s.machine_file,
            "the machine policy file security.crypto.requireFips".to_owned(),
        ),
        (
            s.env_file,
            "the LUCID_MANAGED_CONFIG policy file security.crypto.requireFips".to_owned(),
        ),
    ]
    .into_iter()
    .filter(|(config, _)| managed_require_fips(*config))
    .map(|(_, source)| source)
    .collect()
}

/// [`require_fips_from`] over the given files and registry. No trust check: a source can only add the requirement.
pub fn require_fips_by(paths: &PolicyPaths, registry: &RegistryPolicy) -> Vec<String> {
    let load = |p: &Path| match read_policy(p) {
        FileRead::Text { text, .. } => parse_policy(&text).filter(|c| c.0.is_object()),
        FileRead::TooBig { .. } => most_restrictive(),
        _ => None,
    };
    let machine = load(&paths.machine);
    let env = paths.env.as_deref().and_then(load);
    require_fips_from(&FipsPolicySources {
        registry: registry.config.as_ref(),
        machine_file: machine.as_ref(),
        env_file: env.as_ref(),
    })
}

/// [`require_fips_by`] over this process's sources, read once (`managedRequireFipsBy`).
pub fn managed_require_fips_by() -> &'static [String] {
    static BY: OnceLock<Vec<String>> = OnceLock::new();
    BY.get_or_init(|| require_fips_by(&PolicyPaths::from_process(), registry_policy()))
}

// ---- Windows Group Policy -----------------------------------------------------------------------

/// The lines of `reg query` output (`split(/\r?\n/)`).
fn reg_lines(output: &str) -> impl Iterator<Item = &str> {
    output
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
}

/// `^\s+NAME\s{4,}REG_\w+\s{4,}(.*)$` with JS `\s` and `.`.
fn reg_line_regex(name: &str) -> Regex {
    let pattern = format!(
        "^[{WS_CLASS}]+{name}[{WS_CLASS}]{{4,}}REG_[A-Za-z0-9_]+[{WS_CLASS}]{{4,}}([^\\n\\r\\u2028\\u2029]*)$"
    );
    Regex::new(&pattern).expect("constant pattern")
}

/// True when `reg query` output carries a `Json` value that is not a JSON object.
pub fn registry_json_damaged(output: &str) -> bool {
    static LINE: LazyLock<Regex> = LazyLock::new(|| reg_line_regex("Json"));
    reg_lines(output)
        .filter_map(|l| LINE.captures(l))
        .map(|c| js_trim(c.get(1).map_or("", |m| m.as_str())))
        .find(|json| !json.is_empty())
        .is_some_and(|json| !Value::parse(json).is_ok_and(|v| v.is_object()))
}

/// The members of a JSON object, in order.
type Members = Vec<(String, Value)>;

/// JS object spread: an object's members, an array's or string's indices, nothing for the rest.
fn spread(v: Option<&Value>) -> Members {
    match v {
        Some(Value::Object(m)) => m.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .enumerate()
            .map(|(i, x)| (i.to_string(), x.clone()))
            .collect(),
        Some(Value::String(s)) => s
            .chars()
            .enumerate()
            .map(|(i, c)| (i.to_string(), Value::String(c.to_string())))
            .collect(),
        _ => Vec::new(),
    }
}

/// `target[key] = value`: an existing key keeps its place.
fn set(target: &mut Members, key: &str, value: Value) {
    match target.iter_mut().find(|(k, _)| k == key) {
        Some(entry) => entry.1 = value,
        None => target.push((key.to_owned(), value)),
    }
}

fn member<'a>(m: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    m.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// The values of one `reg query` run.
struct RegValues<'a>(std::collections::HashMap<&'a str, &'a str>);

impl RegValues<'_> {
    fn text(&self, name: &str) -> Option<Value> {
        let v = js_trim(self.0.get(name)?);
        (!v.is_empty()).then(|| Value::String(v.to_owned()))
    }

    /// A `REG_DWORD` prints as hex; any nonzero is true (`parseInt(v, 16)`).
    fn flag(&self, name: &str) -> Option<Value> {
        let v = self.0.get(name)?;
        Some(Value::Bool(
            parse_hex(v).is_some_and(|n| n.is_finite() && n != 0.0),
        ))
    }

    /// A `REG_DWORD`'s number, only in the `0x...` form.
    fn number(&self, name: &str) -> Option<Value> {
        let v = js_trim(self.0.get(name)?);
        let digits = v.strip_prefix("0x").or_else(|| v.strip_prefix("0X"))?;
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        parse_hex(v).map(Value::Number)
    }

    /// `REG_MULTI_SZ` (printed with `\0` between entries) or a comma or semicolon separated `REG_SZ`.
    fn list(&self, name: &str) -> Option<Value> {
        let v = *self.0.get(name)?;
        let parts: Vec<&str> = if v.contains("\\0") {
            v.split("\\0").collect()
        } else {
            v.split([',', ';']).collect()
        };
        let parts: Vec<Value> = parts
            .into_iter()
            .map(js_trim)
            .filter(|s| !s.is_empty())
            .map(|s| Value::String(s.to_owned()))
            .collect();
        (!parts.is_empty()).then_some(Value::Array(parts))
    }

    /// Copies `name` to `target[key]` when `read` yields a value.
    fn overlay(
        &self,
        target: &mut Members,
        key: &str,
        name: &str,
        read: fn(&Self, &str) -> Option<Value>,
    ) {
        if let Some(v) = read(self, name) {
            set(target, key, v);
        }
    }
}

/// `parseInt(v.trim(), 16)`: the leading hex digits, after an optional sign and `0x`.
fn parse_hex(v: &str) -> Option<f64> {
    let v = js_trim(v);
    let (sign, v) = match v.strip_prefix('-') {
        Some(rest) => (-1.0, rest),
        None => (1.0, v.strip_prefix('+').unwrap_or(v)),
    };
    let v = v
        .strip_prefix("0x")
        .or_else(|| v.strip_prefix("0X"))
        .unwrap_or(v);
    let mut digits = v.chars().map_while(|c| c.to_digit(16)).peekable();
    digits.peek()?;
    Some(sign * digits.fold(0.0, |n, d| n * 16.0 + f64::from(d)))
}

/// Parses `reg query <key> /s` output into a policy: a `Json` value is the base and the known flat values overlay
/// it. Unknown values are ignored; output without values is `None`.
pub fn parse_registry_policy(output: &str) -> Option<ManagedConfig> {
    static LINE: LazyLock<Regex> = LazyLock::new(|| reg_line_regex("([^\\n\\r\\u2028\\u2029]+?)"));
    let values = RegValues(
        reg_lines(output)
            .filter_map(|l| LINE.captures(l))
            .filter_map(|c| Some((js_trim(c.get(1)?.as_str()), c.get(2)?.as_str())))
            .collect(),
    );
    if values.0.is_empty() {
        return None;
    }

    let mut cfg: Members = values
        .text("Json")
        .and_then(|json| parse_policy(json.as_str()?))
        .map(|c| spread(Some(&c.0)))
        .unwrap_or_default();
    let v = &values;

    v.overlay(&mut cfg, "orgName", "OrgName", RegValues::text);
    v.overlay(&mut cfg, "asksageOnly", "AsksageOnly", RegValues::flag);
    if let Some(channel) = v.text("UpdateChannel")
        && matches!(channel.as_str(), Some("github" | "feed" | "managed"))
    {
        set(&mut cfg, "updateChannel", channel);
    }
    v.overlay(&mut cfg, "updateFeedUrl", "UpdateFeedUrl", RegValues::text);

    overlay_security(&mut cfg, v);

    section(&mut cfg, "models", |s| {
        v.overlay(s, "asksageOnly", "ModelsAsksageOnly", RegValues::flag);
        v.overlay(s, "allowed", "ModelsAllowed", RegValues::list);
        v.overlay(s, "denied", "ModelsDenied", RegValues::list);
        v.overlay(s, "lock", "ModelsLock", RegValues::flag);
    });

    v.overlay(
        &mut cfg,
        "workspaceRoots",
        "WorkspaceRoots",
        RegValues::list,
    );
    v.overlay(&mut cfg, "browserRelay", "BrowserRelay", RegValues::text);
    v.overlay(
        &mut cfg,
        "browserRelayExtensionDir",
        "BrowserRelayExtensionDir",
        RegValues::text,
    );

    if let Some(agent_names) = v.flag("NotificationAgentNames") {
        let mut features = spread(member(&cfg, "features"));
        set(&mut features, "agentNames", agent_names);
        set(&mut cfg, "features", Value::Object(features));
    }

    section(&mut cfg, "collab", |s| {
        v.overlay(s, "allowServe", "CollabAllowServe", RegValues::flag);
        v.overlay(s, "allowedBinds", "CollabAllowedBinds", RegValues::list);
        v.overlay(s, "allowedRelays", "CollabAllowedRelays", RegValues::list);
        v.overlay(s, "lock", "CollabLock", RegValues::flag);
    });

    section(&mut cfg, "logging", |s| {
        v.overlay(s, "enabled", "LoggingEnabled", RegValues::flag);
        if let Some(sink) = v.text("LoggingSink")
            && matches!(
                sink.as_str(),
                Some(
                    "file" | "splunk" | "syslog" | "elastic" | "aws" | "azure" | "gcp" | "tenable"
                )
            )
        {
            set(s, "sink", sink);
        }
        v.overlay(s, "endpoint", "LoggingEndpoint", RegValues::text);
        if let Some(format) = v.text("LoggingFormat")
            && matches!(format.as_str(), Some("ocsf" | "cef" | "json"))
        {
            set(s, "format", format);
        }
    });

    (!cfg.is_empty()).then_some(ManagedConfig(Value::Object(cfg)))
}

/// Overlays flat values onto `cfg[key]`, writing it back only when it ends up non-empty.
fn section(cfg: &mut Members, key: &str, fill: impl FnOnce(&mut Members)) {
    let mut s = spread(member(cfg, key));
    fill(&mut s);
    if !s.is_empty() {
        set(cfg, key, Value::Object(s));
    }
}

fn overlay_security(cfg: &mut Members, v: &RegValues<'_>) {
    section(cfg, "security", |security| {
        section(security, "attachments", |s| {
            v.overlay(s, "enabled", "AttachmentsEnabled", RegValues::flag);
            v.overlay(s, "maxFiles", "AttachmentsMaxFiles", RegValues::number);
            v.overlay(s, "maxBytes", "AttachmentsMaxBytes", RegValues::number);
            v.overlay(
                s,
                "retentionDays",
                "AttachmentsRetentionDays",
                RegValues::number,
            );
        });
        section(security, "crypto", |s| {
            v.overlay(s, "requireFips", "CryptoRequireFips", RegValues::flag);
        });
        section(security, "sandbox", |s| {
            v.overlay(s, "allowUserOff", "SandboxAllowUserOff", RegValues::flag);
            v.overlay(s, "readFolders", "SandboxReadFolders", RegValues::list);
            v.overlay(
                s,
                "readWriteFolders",
                "SandboxReadWriteFolders",
                RegValues::list,
            );
            v.overlay(s, "lockUserFolders", "SandboxLockFolders", RegValues::flag);
        });
        section(security, "exec", |s| {
            if let Some(tier) = v.text("ExecMaxAutoTier")
                && RiskTier::from_value(&tier).is_some()
            {
                set(s, "maxAutoTier", tier);
            }
            v.overlay(
                s,
                "disableDangerMode",
                "ExecDisableDangerMode",
                RegValues::flag,
            );
            v.overlay(s, "lock", "ExecLock", RegValues::flag);
            v.overlay(s, "denylist", "ExecDenylist", RegValues::list);
            v.overlay(
                s,
                "requireIsolation",
                "ExecRequireIsolation",
                RegValues::flag,
            );
        });
        section(security, "egress", |s| {
            v.overlay(s, "allowedHosts", "EgressAllowedHosts", RegValues::list);
            v.overlay(s, "deniedHosts", "EgressDeniedHosts", RegValues::list);
            v.overlay(
                s,
                "disableDangerMode",
                "EgressDisableDangerMode",
                RegValues::flag,
            );
            v.overlay(s, "lock", "EgressLock", RegValues::flag);
        });
        section(security, "loop", |s| {
            if let Some(tier) = v.text("LoopMaxAutoTier")
                && RiskTier::from_value(&tier).is_some()
            {
                set(s, "maxAutoTier", tier);
            }
            v.overlay(s, "lock", "LoopLock", RegValues::flag);
        });
    });
}

/// `{ ...base, ...over }` over the members of two values.
fn spread_both(base: Option<&Value>, over: Option<&Value>) -> Members {
    let mut out = spread(base);
    for (k, v) in spread(over) {
        set(&mut out, &k, v);
    }
    out
}

/// Overlays `over` onto `base`: `over` wins per key, and the `security`, `models`, `logging`, `collab` and
/// `features` blocks merge one level down, so a file overriding one knob keeps the registry's others.
pub fn merge_managed(
    base: Option<ManagedConfig>,
    over: Option<ManagedConfig>,
) -> Option<ManagedConfig> {
    let (base, over) = match (base, over) {
        (Some(base), Some(over)) => (base, over),
        (base, over) => return over.or(base),
    };
    let mut merged = spread_both(Some(&base.0), Some(&over.0));
    let either = |key: &str| truthy(base.get(&[key])) || truthy(over.get(&[key]));
    if either("security") {
        let mut security = spread_both(base.get(&["security"]), over.get(&["security"]));
        for knob in ["exec", "egress", "loop", "sandbox", "crypto", "attachments"] {
            let b = base.get(&["security", knob]);
            let o = over.get(&["security", knob]);
            if truthy(b) || truthy(o) {
                set(&mut security, knob, Value::Object(spread_both(b, o)));
            }
        }
        set(&mut merged, "security", Value::Object(security));
    }
    for block in ["models", "logging", "collab", "features"] {
        if either(block) {
            let both = spread_both(base.get(&[block]), over.get(&[block]));
            set(&mut merged, block, Value::Object(both));
        }
    }
    Some(ManagedConfig(Value::Object(merged)))
}

// ---- attribution, updates -----------------------------------------------------------------------

/// Whether `email` satisfies `attribution.allowedEmailDomains` (true when there is no such rule). A value the TS
/// would throw on (not a list, or an entry that is not a string) refuses.
pub fn email_domain_allowed(email: &str, mc: Option<&ManagedConfig>) -> bool {
    let Some(domains) = mc
        .and_then(|m| m.get(&["attribution", "allowedEmailDomains"]))
        .filter(|d| truthy(Some(d)))
    else {
        return true;
    };
    let Value::Array(domains) = domains else {
        return false;
    };
    if domains.is_empty() {
        return true;
    }
    let email = js_trim(email).to_lowercase();
    for domain in domains {
        let Some(domain) = domain.as_str() else {
            return false;
        };
        let domain = domain.to_lowercase();
        let domain = domain.strip_prefix('@').unwrap_or(&domain);
        if email.ends_with(&format!("@{domain}")) {
            return true;
        }
    }
    false
}

/// Whether the user may skip the email prompt.
pub fn skip_allowed(mc: Option<&ManagedConfig>) -> bool {
    let Some(a) = mc
        .and_then(|m| m.get(&["attribution"]))
        .filter(|a| truthy(Some(a)))
    else {
        return true;
    };
    !truthy(a.get("requireEmail")) && a.get("allowSkip").and_then(Value::as_bool) != Some(false)
}

/// The in-app update channel (ADR-A009). `Debug` hides the feed URL, which may carry credentials.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum UpdatePolicy {
    /// The public feed.
    Github,
    /// A customer-hosted mirror.
    Feed {
        /// Its URL.
        feed_url: String,
    },
    /// IT owns the version; no in-app check.
    Managed,
}

impl UpdatePolicy {
    /// The channel's TS string literal.
    pub fn channel(&self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::Feed { .. } => "feed",
            Self::Managed => "managed",
        }
    }
}

impl fmt::Debug for UpdatePolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.channel())
    }
}

/// An update feed the updater may call: https anywhere, http only on a loopback host.
fn safe_feed_url(raw: &str) -> bool {
    url_parts(raw).is_some_and(|u| {
        u.scheme == "https"
            || (u.scheme == "http"
                && ["localhost", "127.0.0.1", "[::1]"].contains(&u.host.as_str()))
    })
}

/// The update policy: an unset or unknown channel is github, and a feed without a usable URL disables the check.
pub fn resolve_update_policy(mc: Option<&ManagedConfig>) -> UpdatePolicy {
    let text = |key: &str| mc.and_then(|m| m.get(&[key])).and_then(Value::as_str);
    match text("updateChannel") {
        Some("managed") => UpdatePolicy::Managed,
        Some("feed") => {
            let url = js_trim(text("updateFeedUrl").unwrap_or_default());
            if safe_feed_url(url) {
                UpdatePolicy::Feed {
                    feed_url: url.to_owned(),
                }
            } else {
                UpdatePolicy::Managed
            }
        }
        _ => UpdatePolicy::Github,
    }
}

/// [`resolve_update_policy`] over the live policy.
pub fn update_policy() -> UpdatePolicy {
    resolve_update_policy(managed_config().config.as_ref())
}

// ---- clamps and locks ---------------------------------------------------------------------------

/// The auto-run tier never exceeds the managed ceiling. An unset user choice is T0; an unset ceiling is none.
pub fn clamp_to_managed(user: Option<RiskTier>, ceiling: Option<RiskTier>) -> RiskTier {
    let user = user.unwrap_or(RiskTier::T0);
    ceiling.map_or(user, |c| user.min(c))
}

/// Which allow-all switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum DangerKind {
    /// Exec.
    Exec,
    /// Egress.
    Egress,
}

/// Whether the allow-all mode of `kind` is permitted.
pub fn danger_mode_allowed(kind: DangerKind, mc: Option<&ManagedConfig>) -> bool {
    let section = match kind {
        DangerKind::Exec => "exec",
        DangerKind::Egress => "egress",
    };
    !truthy(mc.and_then(|m| m.get(&["security", section, "disableDangerMode"])))
}

/// Whether `model_id` may route: a denied substring blocks, then a non-empty allow list restricts. A list the TS
/// would throw on refuses.
pub fn model_allowed(model_id: &str, mc: Option<&ManagedConfig>) -> bool {
    let Some(models) = mc
        .and_then(|m| m.get(&["models"]))
        .filter(|m| truthy(Some(m)))
    else {
        return true;
    };
    let id = js_trim(model_id).to_lowercase();
    if id.is_empty() {
        return true;
    }
    let hit = |list: &[String]| {
        list.iter()
            .filter(|x| !x.is_empty())
            .any(|x| id.contains(&x.to_lowercase()))
    };
    match PolicyList::from_value(models.get("denied")) {
        PolicyList::Malformed => return false,
        PolicyList::Strings(denied) if hit(&denied) => return false,
        _ => {}
    }
    match PolicyList::from_value(models.get("allowed")) {
        PolicyList::Malformed => false,
        PolicyList::Strings(allowed) => allowed.iter().all(String::is_empty) || hit(&allowed),
        PolicyList::Unset => true,
    }
}

/// Gov-gateway-only routing: the top-level flag or the models block.
pub fn managed_asksage_only(mc: Option<&ManagedConfig>) -> bool {
    mc.is_some_and(|m| truthy(m.get(&["asksageOnly"])) || truthy(m.get(&["models", "asksageOnly"])))
}

/// Whether exec requires runtime isolation (ADR-0157).
pub fn managed_require_isolation(mc: Option<&ManagedConfig>) -> bool {
    truthy(mc.and_then(|m| m.get(&["security", "exec", "requireIsolation"])))
}

/// Whether this one config requires FIPS crypto (only a literal true). The enforced requirement is
/// [`managed_require_fips_by`].
pub fn managed_require_fips(mc: Option<&ManagedConfig>) -> bool {
    mc.and_then(|m| m.get(&["security", "crypto", "requireFips"]))
        .and_then(Value::as_bool)
        == Some(true)
}

/// Whether policy keeps the Windows sandbox switch on.
pub fn managed_sandbox_locks_on(mc: Option<&ManagedConfig>) -> bool {
    managed_require_isolation(mc)
        || mc
            .and_then(|m| m.get(&["security", "sandbox", "allowUserOff"]))
            .and_then(Value::as_bool)
            == Some(false)
}

/// The effective attachment limits (`AttachPolicyView`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "the TS `AttachPolicyView` object"
)]
pub struct AttachPolicyView {
    /// Attachments are on.
    pub enabled: bool,
    /// Files per message.
    pub files: u32,
    /// Bytes per file.
    pub bytes: u64,
    /// Days a staged copy is kept.
    pub retention_days: u32,
}

/// A policy number floored into `1..=ceiling`; anything else keeps the ceiling.
fn limit(v: Option<&Value>, ceiling: u64) -> u64 {
    let Some(n) = v.and_then(Value::as_f64).filter(|n| n.is_finite()) else {
        return ceiling;
    };
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a float to integer cast saturates, and the clamp bounds the result"
    )]
    let n = n.floor() as u64;
    n.clamp(1, ceiling)
}

/// The attachment policy (ADR-0598): a policy can only tighten; only a literal `enabled: false` turns it off.
pub fn managed_attachment_policy(mc: Option<&ManagedConfig>) -> AttachPolicyView {
    let a = mc.and_then(|m| m.get(&["security", "attachments"]));
    let at = |key: &str, ceiling: u64| limit(a.and_then(|a| a.get(key)), ceiling);
    let small =
        |key: &str, ceiling: u32| u32::try_from(at(key, u64::from(ceiling))).unwrap_or(ceiling);
    AttachPolicyView {
        enabled: a.and_then(|a| a.get("enabled")).and_then(Value::as_bool) != Some(false),
        files: small("maxFiles", ATTACH_LIMITS.files),
        bytes: at("maxBytes", ATTACH_LIMITS.bytes),
        retention_days: small("retentionDays", ATTACH_LIMITS.retention_days),
    }
}

/// The same value for `lucid-base`, which reads `serde_json`.
fn to_serde(v: &Value) -> serde_json::Value {
    match v {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(*b),
        // A non-finite number (`1e999`) has no JSON form; no catalog field reads a number.
        Value::Number(n) => serde_json::Number::from_f64(*n)
            .map_or(serde_json::Value::Null, serde_json::Value::Number),
        Value::String(s) => serde_json::Value::String(s.clone()),
        Value::Array(a) => serde_json::Value::Array(a.iter().map(to_serde).collect()),
        Value::Object(m) => {
            serde_json::Value::Object(m.iter().map(|(k, v)| (k.clone(), to_serde(v))).collect())
        }
    }
}

/// The org's MCP catalog, normalized (ADR-0616).
pub fn managed_mcp_catalog(mc: Option<&ManagedConfig>) -> Vec<McpCatalogEntry> {
    mc.and_then(|m| m.get(&["mcpCatalog"]))
        .map(|c| normalize_org_catalog(&to_serde(c)))
        .unwrap_or_default()
}

/// Whether users and the agent may not add sandbox folders.
pub fn managed_sandbox_folders_locked(mc: Option<&ManagedConfig>) -> bool {
    truthy(mc.and_then(|m| m.get(&["security", "sandbox", "lockUserFolders"])))
}

/// The admin-approved sandbox folders, unexpanded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "the TS `{ read, readWrite }` object"
)]
pub struct SandboxFolders {
    /// Read only.
    pub read: Vec<String>,
    /// Read and write.
    pub read_write: Vec<String>,
}

/// The policy folder lists, trimmed; entries that are not strings or are blank are dropped.
pub fn managed_sandbox_folders(mc: Option<&ManagedConfig>) -> SandboxFolders {
    let clean = |key: &str| {
        mc.and_then(|m| m.get(&["security", "sandbox", key]))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(js_trim))
            .filter(|x| !x.is_empty())
            .map(str::to_owned)
            .collect()
    };
    SandboxFolders {
        read: clean("readFolders"),
        read_write: clean("readWriteFolders"),
    }
}

/// The folder-browser and workspace roots (ADR-0103), or `None` when unrestricted.
pub fn managed_workspace_roots(mc: Option<&ManagedConfig>) -> Option<Vec<String>> {
    let roots = mc?.get(&["workspaceRoots"])?.as_array()?;
    (!roots.is_empty()).then(|| {
        roots
            .iter()
            .map(js_string)
            .filter(|s| !s.is_empty())
            .collect()
    })
}

// ---- browser relay ------------------------------------------------------------------------------

/// What the admin allows for the Chrome relay host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum BrowserRelayMode {
    /// Refuses installing it.
    Off,
    /// The user may install it.
    User,
    /// Registered at engine start.
    Auto,
}

/// The browser relay policy.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "the TS `BrowserRelayPolicy` object"
)]
pub struct BrowserRelayPolicy {
    /// Mode.
    pub mode: BrowserRelayMode,
    /// The admin's fixed extension folder.
    pub extension_dir: Option<String>,
    /// The admin set either key.
    pub managed: bool,
}

/// Node's `path.isAbsolute`.
#[cfg(windows)]
fn is_absolute(p: &str) -> bool {
    match p.as_bytes() {
        [b'/' | b'\\', ..] => true,
        [drive, b':', b'/' | b'\\', ..] => drive.is_ascii_alphabetic(),
        _ => false,
    }
}

#[cfg(not(windows))]
fn is_absolute(p: &str) -> bool {
    p.starts_with('/')
}

/// The relay policy: absent is "user", an unknown string is "off", a relative extension folder is ignored.
pub fn managed_browser_relay(mc: Option<&ManagedConfig>) -> BrowserRelayPolicy {
    let text = |key: &str| {
        js_trim(
            mc.and_then(|m| m.get(&[key]))
                .and_then(Value::as_str)
                .unwrap_or_default(),
        )
    };
    let raw = text("browserRelay").to_lowercase();
    let dir = text("browserRelayExtensionDir");
    BrowserRelayPolicy {
        mode: match raw.as_str() {
            "" | "user" => BrowserRelayMode::User,
            "auto" => BrowserRelayMode::Auto,
            _ => BrowserRelayMode::Off,
        },
        extension_dir: (!dir.is_empty() && is_absolute(dir)).then(|| dir.to_owned()),
        managed: !raw.is_empty() || !dir.is_empty(),
    }
}

// ---- scheduled jobs and fleet -------------------------------------------------------------------

/// The scheduled-job policy (ADR-0483).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS `JobsPolicy` object")]
#[expect(clippy::struct_excessive_bools, reason = "mirrors the TS interface")]
pub struct JobsPolicy {
    /// Jobs may be armed and fire.
    pub enabled: bool,
    /// The organization turned external wake on.
    pub allow_external_wake: bool,
    /// The organization set it to anything else, so the user cannot turn it on.
    pub external_wake_forced_off: bool,
    /// Highest tier a job may auto-approve.
    pub max_auto_tier: Option<RiskTier>,
    /// Cap on armed jobs.
    pub max_armed: Option<u64>,
    /// Jobs cannot be created, edited, armed or deleted.
    pub lock: bool,
}

/// A managed count: unset is no cap; anything but a finite number of at least 0 is 0.
fn managed_count(v: Option<&Value>) -> Option<u64> {
    let v = v?;
    let n = v
        .as_f64()
        .filter(|n| n.is_finite() && *n >= 0.0)
        .unwrap_or(0.0);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "n is finite and not negative; a float to integer cast saturates"
    )]
    let n = n.floor() as u64;
    Some(n)
}

/// The job policy. A value of the wrong type fails closed: a switch reads off, a tier T0, a count 0, a lock locked.
pub fn managed_jobs_policy(mc: Option<&ManagedConfig>) -> JobsPolicy {
    let key = |name: &str| mc.and_then(|m| m.get(&["jobs", name]));
    let on = |v: Option<&Value>| v.is_none_or(|v| v.as_bool() == Some(true));
    let wake = key("allowExternalWake");
    let allow_external_wake = wake.and_then(Value::as_bool) == Some(true);
    JobsPolicy {
        enabled: on(key("enabled")),
        allow_external_wake,
        external_wake_forced_off: wake.is_some() && !allow_external_wake,
        max_auto_tier: key("maxAutoTier").map(|v| RiskTier::from_value(v).unwrap_or(RiskTier::T0)),
        max_armed: managed_count(key("maxArmed")),
        lock: key("lock").is_some_and(|v| v.as_bool() != Some(false)),
    }
}

/// Whether a scheduled job may turn its lane's auto-approve on: only when neither ceiling is below T4.
pub fn job_auto_allowed(mc: Option<&ManagedConfig>) -> bool {
    let jobs = managed_jobs_policy(mc).max_auto_tier;
    let loops = mc.and_then(ManagedConfig::loop_max_auto_tier);
    let ceiling = match jobs {
        None => loops,
        Some(jobs) => Some(clamp_to_managed(Some(jobs), loops)),
    };
    ceiling.is_none_or(|c| c == RiskTier::T4)
}

/// The cap on concurrent Fleet lanes, `None` when unset (a bad value is 0).
pub fn managed_fleet_max_lanes(mc: Option<&ManagedConfig>) -> Option<u64> {
    managed_count(mc.and_then(|m| m.get(&["fleet", "maxLanes"])))
}

// ---- collaboration relay (ADR-0193) -------------------------------------------------------------

/// Why a relay bind or connection was refused; the text is shown to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS refusal reason")]
pub struct RelayRefused(pub String);

impl fmt::Display for RelayRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RelayRefused {}

/// A host in comparable form: trimmed, lowercased, without IPv6 brackets.
fn bare_host(host: &str) -> String {
    strip_brackets(&js_trim(host).to_lowercase())
}

/// `host`, `host:port` or `[v6]:port` to its lowercased host and port (a port that is not a number is NaN, which
/// matches nothing).
fn split_host_port(entry: &str) -> (String, Option<f64>) {
    let s = js_trim(entry);
    if let Some((host, rest)) = s.strip_prefix('[').and_then(|s| s.split_once(']'))
        && !host.is_empty()
    {
        if rest.is_empty() {
            return (host.to_lowercase(), None);
        }
        if let Some(port) = rest.strip_prefix(':')
            && !port.is_empty()
            && port.bytes().all(|b| b.is_ascii_digit())
        {
            return (host.to_lowercase(), Some(js_to_number(port)));
        }
    }
    match s.split_once(':') {
        Some((host, port)) if !port.contains(':') => (
            host.to_lowercase(),
            (!port.is_empty()).then(|| js_to_number(port)),
        ),
        _ => (s.to_lowercase(), None),
    }
}

/// Whether any allowlist entry covers `host:port`. An entry the TS would throw on (not a string or null) stops the
/// search with no match.
fn listed(entries: &[Value], host: &str, port: f64) -> bool {
    let host = bare_host(host);
    for entry in entries {
        let entry = match entry {
            Value::String(s) => s.as_str(),
            Value::Null => "",
            _ => return false,
        };
        let (want, want_port) = split_host_port(entry);
        #[expect(
            clippy::float_cmp,
            reason = "ports are whole numbers, compared exactly as the TS does"
        )]
        let port_ok = want_port.is_none_or(|p| p == port);
        if !want.is_empty() && want == host && port_ok {
            return true;
        }
    }
    false
}

/// Whether the user may host the embedded relay at all.
pub fn collab_serve_allowed(mc: Option<&ManagedConfig>) -> bool {
    mc.and_then(|m| m.get(&["collab", "allowServe"]))
        .and_then(Value::as_bool)
        != Some(false)
}

/// The gate for the embedded relay's inbound listener: loopback is always allowed, a managed `allowedBinds` list is
/// absolute, and under management without one only loopback binds.
///
/// # Errors
/// [`RelayRefused`] with the reason shown to the user.
pub fn authorize_relay_bind(
    host: &str,
    port: u16,
    mc: Option<&ManagedConfig>,
) -> Result<(), RelayRefused> {
    let org = mc.map_or_else(
        || "your organization".to_owned(),
        ManagedConfig::org_or_default,
    );
    if !collab_serve_allowed(mc) {
        return Err(RelayRefused(format!(
            "hosting a collaboration relay is disabled by {org}"
        )));
    }
    if matches!(bare_host(host).as_str(), "127.0.0.1" | "::1" | "localhost") {
        return Ok(());
    }
    let binds = mc
        .and_then(|m| m.get(&["collab", "allowedBinds"]))
        .and_then(Value::as_array)
        .filter(|b| !b.is_empty());
    match binds {
        Some(binds) if listed(binds, host, f64::from(port)) => Ok(()),
        Some(_) => Err(RelayRefused(format!(
            "bind {host}:{port} is not in the managed relay allowlist ({org})"
        ))),
        None if mc.is_some() => Err(RelayRefused(format!(
            "binding the relay to a non-localhost address requires an admin allowlist ({org})"
        ))),
        None => Ok(()),
    }
}

/// The gate for connecting to a relay endpoint (a `ws(s)://` URL or `host[:port]`); restricts only when
/// `allowedRelays` is a non-empty list.
///
/// # Errors
/// [`RelayRefused`] for an unlisted or malformed endpoint.
pub fn authorize_relay_connect(
    endpoint: &str,
    mc: Option<&ManagedConfig>,
) -> Result<(), RelayRefused> {
    let Some((mc, allow)) = mc.and_then(|m| {
        let allow = m.get(&["collab", "allowedRelays"])?.as_array()?;
        (!allow.is_empty()).then_some((m, allow))
    }) else {
        return Ok(());
    };
    let has_scheme = ["ws://", "wss://"].iter().any(|s| {
        endpoint
            .get(..s.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(s))
    });
    let url = if has_scheme {
        url_parts(endpoint)
    } else {
        url_parts(&format!("ws://{endpoint}"))
    };
    let Some(url) = url else {
        return Err(RelayRefused("malformed relay endpoint".to_owned()));
    };
    let host = url.host.to_lowercase();
    let port = url
        .port
        .unwrap_or(if url.scheme == "wss" { 443 } else { 80 });
    if listed(allow, &host, f64::from(port)) {
        return Ok(());
    }
    Err(RelayRefused(format!(
        "relay {host} is not in the approved relay list ({})",
        mc.org_or_default()
    )))
}

// ---- locks --------------------------------------------------------------------------------------

/// Which UI controls the policy locks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS `ManagedLocks` object")]
#[expect(clippy::struct_excessive_bools, reason = "mirrors the TS interface")]
pub struct ManagedLocks {
    /// Exec controls.
    pub exec: bool,
    /// Egress controls.
    pub egress: bool,
    /// Loop dial.
    pub r#loop: bool,
    /// Model picker.
    pub models: bool,
    /// Collaboration controls.
    pub collab: bool,
}

/// The locks: forcing `AskSage` only also locks models, and `allowServe: false` also locks collaboration.
pub fn managed_locks(mc: Option<&ManagedConfig>) -> ManagedLocks {
    let locked = |path: &[&str]| truthy(mc.and_then(|m| m.get(path)));
    ManagedLocks {
        exec: locked(&["security", "exec", "lock"]),
        egress: locked(&["security", "egress", "lock"]),
        r#loop: locked(&["security", "loop", "lock"]),
        models: locked(&["models", "lock"]) || managed_asksage_only(mc),
        collab: locked(&["collab", "lock"]) || !collab_serve_allowed(mc),
    }
}

// The one test here drives `/bin/sh`.
#[cfg(all(test, unix))]
mod tests {
    use super::run_bounded;
    use std::process::Command;
    use std::time::{Duration, Instant};

    fn sh(script: &str) -> Command {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", script]);
        c
    }

    #[test]
    fn a_child_is_bounded_in_output_time_and_status() {
        // The cases that do not test the deadline get a long one: a loaded runner starts `sh` slowly.
        let patient = |s: &str| run_bounded(sh(s), 8, Duration::from_secs(10));
        assert_eq!(
            patient("printf 12345678").as_deref(),
            Some(&b"12345678"[..])
        );
        assert_eq!(patient("printf 123456789"), None, "over the cap");
        assert_eq!(patient("printf x; exit 1"), None, "failed exit");
        let run = |s: &str| run_bounded(sh(s), 8, Duration::from_millis(400));
        let start = Instant::now();
        assert_eq!(run("exec sleep 5"), None, "over the deadline");
        assert_eq!(run("exec yes"), None, "endless output");
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "{:?}",
            start.elapsed()
        );
    }
}
