// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/managed_config.ts`: the admin-placed, read-only policy (machine file, Windows Group Policy, or the
//! file `LUCID_MANAGED_CONFIG` names) and the clamp and lock helpers every decision point calls. Follows ADR-0844:
//! [`load_policy`] answers with "no policy", "this policy" or "cannot be used", and a [`ManagedConfig`] only ever
//! holds known settings of the right type. LUCID never writes the file.

use std::ffi::OsString;
use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::sync::{LazyLock, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use lucid_attach::attach_kinds::ATTACH_LIMITS;
use lucid_base::mcp_catalog::{McpCatalogEntry, normalize_org_catalog};

use crate::fsread::{FileCheck, read_policy_file};
use crate::json::{REPEATED, Value};
use crate::jsutil::{js_to_number, js_trim};
use crate::lockdown_route::{strip_brackets, url_parts};

mod group_policy;
mod machine_file;
#[cfg(any(windows, test))]
mod query;
mod rules;

pub use group_policy::{GPO_KEY, GroupPolicy, parse_registry_policy, registry_json_damaged};
#[cfg(unix)]
pub use machine_file::{FileFacts, owner_problem};
pub use machine_file::{WhoCanChange, who_can_change};
pub(crate) use rules::EVERY_PROGRAM;
use rules::{Members, close_lists, conform, member, set, strictest};

// ---- the policy value ---------------------------------------------------------------------------

/// A policy: a JSON object in which every known setting has its type or its strictest value. Null counts as absent,
/// and unknown keys are kept. `Debug` prints the key names only: a policy may hold tokens.
#[derive(Clone, PartialEq)]
pub struct ManagedConfig(Members);

impl fmt::Debug for ManagedConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let keys: Vec<&str> = self.0.iter().map(|(k, _)| k.as_str()).collect();
        f.debug_struct("ManagedConfig")
            .field("keys", &keys)
            .finish_non_exhaustive()
    }
}

impl ManagedConfig {
    /// One policy text as [`load_policy`] reads it; `None` when it cannot be used.
    pub fn parse(text: &str) -> Option<Self> {
        parse_policy(text).ok().map(Self::closed)
    }

    fn closed(mut self) -> Self {
        close_lists(&mut self.0);
        self
    }

    /// The value at a key path, e.g. `["security", "exec"]`; `None` when absent and for an empty path.
    pub fn get(&self, path: &[&str]) -> Option<&Value> {
        let (first, rest) = path.split_first()?;
        rest.iter()
            .try_fold(member(&self.0, first)?, |v, key| v.get(key))
    }

    /// Is the switch at `path` on?
    fn on(&self, path: &[&str]) -> bool {
        self.switch(path) == Some(true)
    }

    fn switch(&self, path: &[&str]) -> Option<bool> {
        self.get(path).and_then(Value::as_bool)
    }

    /// `orgName`.
    pub fn org_name(&self) -> Option<&str> {
        self.get(&["orgName"]).and_then(Value::as_str)
    }

    fn org_or_default(&self) -> &str {
        self.org_name().unwrap_or("your organization")
    }

    /// `security.exec`, or `None` when the section is absent.
    pub fn exec_policy(&self) -> Option<ManagedExecPolicy> {
        let at = |key| ["security", "exec", key];
        self.get(&["security", "exec"])?;
        Some(ManagedExecPolicy {
            max_auto_tier: self.get(&at("maxAutoTier")).and_then(RiskTier::from_value),
            disable_danger_mode: self.on(&at("disableDangerMode")),
            denylist: PolicyList::from_value(self.get(&at("denylist"))),
            require_isolation: self.on(&at("requireIsolation")),
            lock: self.on(&at("lock")),
        })
    }

    /// `security.egress`, or `None` when the section is absent.
    pub fn egress_policy(&self) -> Option<ManagedEgressPolicy> {
        let at = |key| ["security", "egress", key];
        self.get(&["security", "egress"])?;
        Some(ManagedEgressPolicy {
            allowed_hosts: PolicyList::from_value(self.get(&at("allowedHosts"))),
            denied_hosts: PolicyList::from_value(self.get(&at("deniedHosts"))),
            disable_danger_mode: self.on(&at("disableDangerMode")),
            lock: self.on(&at("lock")),
        })
    }

    /// `security.loop.maxAutoTier`.
    pub fn loop_max_auto_tier(&self) -> Option<RiskTier> {
        self.get(&["security", "loop", "maxAutoTier"])
            .and_then(RiskTier::from_value)
    }
}

/// The whole object, for a reader of settings that have no helper here.
impl From<ManagedConfig> for Value {
    fn from(config: ManagedConfig) -> Self {
        Self::Object(config.0)
    }
}

/// Is the switch at `path` of this policy on?
fn on(mc: Option<&ManagedConfig>, path: &[&str]) -> bool {
    mc.is_some_and(|m| m.on(path))
}

/// The strings of the list at `path`; none when it is absent.
fn strings<'a>(mc: Option<&'a ManagedConfig>, path: &[&str]) -> impl Iterator<Item = &'a str> {
    mc.and_then(|m| m.get(path))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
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
    /// Anything else; every check that reads it refuses. A [`ManagedConfig`] never holds one.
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

/// The policy in force.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_enums, reason = "a new state must be handled")]
pub enum Policy {
    /// Looked for, and there is none.
    Unmanaged,
    /// This one.
    Managed(ManagedConfig),
    /// A source in force is present and cannot be used. [`strictest_policy`] applies until it is repaired.
    Unusable {
        /// The file, or the registry key.
        source: PathBuf,
        /// Why, as a clause: "it is not valid JSON".
        reason: String,
    },
}

impl Policy {
    /// The settings that apply: none when unmanaged, the strictest ones when the policy cannot be used. A gate that
    /// reads only this needs no check of its own.
    pub fn config(&self) -> Option<&ManagedConfig> {
        match self {
            Self::Unmanaged => None,
            Self::Managed(config) => Some(config),
            Self::Unusable { .. } => Some(strictest_policy()),
        }
    }
}

/// What applies while a policy cannot be used: every restriction on, every list closed.
pub fn strictest_policy() -> &'static ManagedConfig {
    static STRICTEST: LazyLock<ManagedConfig> = LazyLock::new(|| ManagedConfig(strictest()));
    &STRICTEST
}

/// Where a policy may come from.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "built field by field by callers and tests"
)]
pub struct PolicySources {
    /// The admin-only machine file.
    pub machine: PathBuf,
    /// `LUCID_MANAGED_CONFIG`, when set and not empty.
    pub variable: Option<PathBuf>,
    /// Windows Group Policy.
    pub registry: GroupPolicy,
}

impl PolicySources {
    /// The sources of this process. The registry is asked once.
    pub fn from_process() -> Self {
        static REGISTRY: LazyLock<GroupPolicy> = LazyLock::new(read_registry);
        Self::with_registry(REGISTRY.clone())
    }

    fn with_registry(registry: GroupPolicy) -> Self {
        Self {
            machine: machine_policy_path(),
            variable: env_value("LUCID_MANAGED_CONFIG")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            registry,
        }
    }
}

/// How long one registry answer serves [`managed_policy_now`] (`REGISTRY_NOW_MS`).
const REGISTRY_NOW: Duration = Duration::from_secs(2);

/// The policy as its sources say at this call, for a check that runs while LUCID stays open (`managedPolicyNow`): the
/// files are read on every call, the Windows registry at most every two seconds.
pub fn managed_policy_now() -> LoadedPolicy {
    static REGISTRY: Mutex<Option<(Instant, GroupPolicy)>> = Mutex::new(None);
    let registry = {
        let mut kept = REGISTRY.lock().unwrap_or_else(PoisonError::into_inner);
        match &*kept {
            Some((at, registry)) if at.elapsed() < REGISTRY_NOW => registry.clone(),
            _ => {
                let registry = read_registry();
                *kept = Some((Instant::now(), registry.clone()));
                registry
            }
        }
    };
    load_policy(&PolicySources::with_registry(registry))
}

/// The value of the variable `name` as Bun reads it: of a name that is there twice, the last one counts. (The
/// system's own lookup, and so [`std::env::var_os`], takes the first.) Windows matches names without regard to case
/// and keeps one of each.
pub fn env_value(name: &str) -> Option<OsString> {
    if cfg!(windows) {
        return std::env::var_os(name);
    }
    std::env::vars_os()
        .filter_map(|(found, value)| (found == name).then_some(value))
        .last()
}

#[cfg(windows)]
use query::read as read_registry;

#[cfg(not(windows))]
fn read_registry() -> GroupPolicy {
    GroupPolicy::Absent
}

/// `fixed`, or the folder the environment names when there is no `fixed`.
#[cfg(any(windows, test))]
fn windows_folder(fixed: &Path, named: Option<std::ffi::OsString>) -> PathBuf {
    match named {
        Some(named) if !named.is_empty() && !fixed.exists() => named.into(),
        _ => fixed.to_path_buf(),
    }
}

#[cfg(windows)]
fn machine_policy_path() -> PathBuf {
    windows_folder(
        Path::new(r"C:\ProgramData"),
        std::env::var_os("ProgramData"),
    )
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

/// The effective policy and where it came from.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the TS `LoadedPolicy` object")]
pub struct LoadedPolicy {
    /// The policy in force.
    pub policy: Policy,
    /// The file or registry key it came from; `None` when unmanaged.
    pub path: Option<PathBuf>,
    /// The `LUCID_MANAGED_CONFIG` file that is not used because an administrator's source exists.
    pub ignored_variable: Option<PathBuf>,
    /// The sources that require a FIPS 140-validated module (`managedRequireFipsBy`).
    pub fips_by: Vec<String>,
}

/// One source: its policy, `None` when it is absent, or why it cannot be used.
type Source = Result<Option<ManagedConfig>, String>;

const MAX_DEPTH: u32 = 512;

/// Is `json` nested more than [`MAX_DEPTH`] levels deep? Counts brackets outside strings, without recursion.
fn too_deep(json: &str) -> bool {
    let (mut depth, mut quoted, mut escaped) = (0_u32, false, false);
    for b in json.bytes() {
        match b {
            _ if escaped => escaped = false,
            b'\\' if quoted => escaped = true,
            b'"' => quoted = !quoted,
            b'{' | b'[' if !quoted => {
                depth += 1;
                if depth > MAX_DEPTH {
                    return true;
                }
            }
            b'}' | b']' if !quoted => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    false
}

/// Policy text as a policy with every setting conformed, or why it cannot be used.
fn parse_policy(json: &str) -> Result<ManagedConfig, String> {
    if js_trim(json).is_empty() {
        return Err("it is empty".to_owned());
    }
    if too_deep(json) {
        return Err(format!("it is nested more than {MAX_DEPTH} levels deep"));
    }
    match Value::parse_unique(json) {
        Err(e) if e == REPEATED => Err("a setting is written twice".to_owned()),
        Err(_) => Err("it is not valid JSON".to_owned()),
        Ok(Value::Object(members)) => Ok(ManagedConfig(conform(members))),
        Ok(_) => Err("it is not a JSON object".to_owned()),
    }
}

fn read_source(path: &Path, check: Option<FileCheck<'_>>) -> Source {
    read_policy_file(path, check)?
        .map(|text| parse_policy(&text))
        .transpose()
}

/// The machine file, which counts only when `check` finds it to be an administrator's. A link there that leads nowhere
/// is an administrator's file that is missing, not "no policy".
fn read_machine_file(path: &Path, check: FileCheck<'_>) -> Source {
    let broken = |p: &Path| p.is_symlink() && std::fs::metadata(p).is_err();
    match read_source(path, Some(check)) {
        Ok(None) if broken(path) || path.parent().is_some_and(broken) => {
            Err("it is a link to a missing file".to_owned())
        }
        source => source,
    }
}

/// Do both paths name one file by their spelling?
fn same_path(a: &Path, b: &Path) -> bool {
    let spelled = |p: &Path| {
        let mut out = PathBuf::new();
        for part in std::path::absolute(p).ok()?.components() {
            match part {
                Component::ParentDir => {
                    out.pop();
                }
                Component::CurDir => {}
                part => out.push(part),
            }
        }
        Some(if cfg!(windows) {
            out.to_string_lossy().to_lowercase().into()
        } else {
            out
        })
    };
    spelled(a).is_some_and(|a| Some(a) == spelled(b))
}

/// The effective policy of the given sources. The machine file and Group Policy win over the variable's file, which
/// is never merged with them; the machine file wins over Group Policy per setting (ADR-0068). A source in force that
/// cannot be used makes the whole policy [`Policy::Unusable`], and so does a machine file that others than an
/// administrator can write or replace (ADR-R009). A variable's file whose name is not text cannot be used.
pub fn load_policy(s: &PolicySources) -> LoadedPolicy {
    load_policy_with(s, &machine_file::problem)
}

/// [`load_policy`] with another check of who can write the machine file, for tests whose files are the user's. It gets
/// the path and the open file, and gives the reason not to use it.
pub fn load_policy_with(
    s: &PolicySources,
    check: &dyn Fn(&Path, &std::fs::File) -> Option<String>,
) -> LoadedPolicy {
    let machine = read_machine_file(&s.machine, check);
    let variable_path = s.variable.as_deref().filter(|p| !same_path(p, &s.machine));
    // The TypeScript opens the file such a name reads as text, which may be another one.
    let variable = variable_path.map_or(Ok(None), |p| match p.to_str() {
        Some(_) => read_source(p, None),
        None => Err("its name is not text".to_owned()),
    });
    let mut group_path = PathBuf::from(GPO_KEY);
    let group: Source = match &s.registry {
        GroupPolicy::Absent => Ok(None),
        GroupPolicy::Unusable => Err(
            "Group Policy gave no usable answer: the registry tools are refused or too slow, or it is larger than 64 MiB"
                .to_owned(),
        ),
        GroupPolicy::Text(text) => match group_policy::problem(text) {
            Some((below, reason)) => {
                group_path = PathBuf::from(format!("{GPO_KEY}{below}"));
                Err(reason)
            }
            None => Ok(parse_registry_policy(text)),
        },
    };

    let admin = is_admin(&group, &machine);
    let ignored_variable = variable_path
        .filter(|_| admin && variable != Ok(None))
        .map(Path::to_path_buf);
    let fips_by = fips_by(&group, &machine, &variable);
    let (file, file_path) = if admin {
        (machine, Some(s.machine.as_path()))
    } else {
        (variable, variable_path)
    };
    let file_path = || file_path.map(Path::to_path_buf).unwrap_or_default();
    let (policy, path) = match (group, file) {
        (_, Err(reason)) => {
            let source = file_path();
            (
                Policy::Unusable {
                    source: source.clone(),
                    reason,
                },
                Some(source),
            )
        }
        (Err(reason), Ok(_)) => {
            let source = group_path;
            (
                Policy::Unusable {
                    source: source.clone(),
                    reason,
                },
                Some(source),
            )
        }
        (Ok(group), Ok(file)) => {
            let path = if file.is_some() {
                Some(file_path())
            } else {
                group.as_ref().map(|_| group_path)
            };
            let merged = merge_managed(group, file).map(ManagedConfig::closed);
            (merged.map_or(Policy::Unmanaged, Policy::Managed), path)
        }
    };
    LoadedPolicy {
        policy,
        path,
        ignored_variable,
        fips_by,
    }
}

/// [`load_policy`] over this process's sources, read once (`managedConfig`).
pub fn managed_config() -> &'static LoadedPolicy {
    static CONFIG: OnceLock<LoadedPolicy> = OnceLock::new();
    CONFIG.get_or_init(|| load_policy(&PolicySources::from_process()))
}

/// The policy source in force that is present and cannot be used; files are read on every call
/// (`managedPolicyDamaged`). [`managed_config`] already answers with the strictest policy then; this names the source.
pub fn managed_policy_damaged() -> Option<PathBuf> {
    match load_policy(&PolicySources::from_process()).policy {
        Policy::Unusable { source, .. } => Some(source),
        _ => None,
    }
}

/// Does an administrator's source exist, usable or not?
fn is_admin(group: &Source, machine: &Source) -> bool {
    *group != Ok(None) || *machine != Ok(None)
}

/// The sources that require a FIPS 140-validated module: an OR, so no source can turn off another's mandate. One in
/// force that cannot be read may be one that requires it; a variable's file that is not in force says nothing then.
fn fips_by(group: &Source, machine: &Source, variable: &Source) -> Vec<String> {
    let admin = is_admin(group, machine);
    let requires = |s: &Source| matches!(s, Ok(Some(c)) if managed_require_fips(Some(c)));
    let unread = |s: &Source| s.is_err();
    [
        (
            requires(group),
            r"GPO HKLM\Software\Policies\LucidAgentIDE\CryptoRequireFips",
        ),
        (
            requires(machine),
            "the machine policy file security.crypto.requireFips",
        ),
        (
            requires(variable),
            "the LUCID_MANAGED_CONFIG policy file security.crypto.requireFips",
        ),
        (unread(group), "Group Policy, which cannot be read"),
        (
            unread(machine),
            "the machine policy file, which cannot be read",
        ),
        (
            !admin && unread(variable),
            "the LUCID_MANAGED_CONFIG policy file, which cannot be read",
        ),
    ]
    .into_iter()
    .filter(|(required, _)| *required)
    .map(|(_, source)| source.to_owned())
    .collect()
}

/// `{ ...base, ...over }`, with the sections of `deep` merged the same way one level down.
fn merge(base: Members, over: Members, deep: &[&str]) -> Members {
    let mut out = base;
    for (key, v) in over {
        let v = match (member(&out, &key), v) {
            (Some(Value::Object(b)), Value::Object(o)) if deep.contains(&key.as_str()) => {
                let below: &[&str] = if key == "security" {
                    &["exec", "egress", "loop", "sandbox", "crypto", "attachments"]
                } else {
                    &[]
                };
                Value::Object(merge(b.clone(), o, below))
            }
            (_, v) => v,
        };
        set(&mut out, &key, v);
    }
    out
}

/// Overlays `over` onto `base`: `over` wins per setting, in every section, so a file overriding one keeps the
/// registry's others.
pub fn merge_managed(
    base: Option<ManagedConfig>,
    over: Option<ManagedConfig>,
) -> Option<ManagedConfig> {
    let (base, over) = match (base, over) {
        (Some(base), Some(over)) => (base, over),
        (base, over) => return over.or(base),
    };
    let sections = [
        "security",
        "attribution",
        "models",
        "logging",
        "skillRegistry",
        "collab",
        "jobs",
        "fleet",
        "features",
    ];
    Some(ManagedConfig(merge(base.0, over.0, &sections)))
}

// ---- attribution, updates -----------------------------------------------------------------------

/// Whether `email` satisfies `attribution.allowedEmailDomains` (true when there is no such rule).
pub fn email_domain_allowed(email: &str, mc: Option<&ManagedConfig>) -> bool {
    let mut domains = strings(mc, &["attribution", "allowedEmailDomains"]).peekable();
    if domains.peek().is_none() {
        return true;
    }
    let email = js_trim(email).to_lowercase();
    domains.any(|domain| {
        let domain = domain.to_lowercase();
        let domain = domain.strip_prefix('@').unwrap_or(&domain);
        email
            .strip_suffix(domain)
            .is_some_and(|rest| rest.ends_with('@'))
    })
}

/// Whether the user may skip the email prompt.
pub fn skip_allowed(mc: Option<&ManagedConfig>) -> bool {
    !on(mc, &["attribution", "requireEmail"])
        && mc.and_then(|m| m.switch(&["attribution", "allowSkip"])) != Some(false)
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

/// The update policy: an unset channel is github, and a feed without a usable URL disables the check.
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
    resolve_update_policy(managed_config().policy.config())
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
    !on(mc, &["security", section, "disableDangerMode"])
}

/// Whether `model_id` may route: a denied substring blocks, then a non-empty allow list restricts.
pub fn model_allowed(model_id: &str, mc: Option<&ManagedConfig>) -> bool {
    let id = js_trim(model_id).to_lowercase();
    if id.is_empty() {
        return true;
    }
    let hit = |entry: &str| id.contains(&entry.to_lowercase());
    if strings(mc, &["models", "denied"]).any(hit) {
        return false;
    }
    let mut allowed = strings(mc, &["models", "allowed"]).peekable();
    allowed.peek().is_none() || allowed.any(hit)
}

/// Gov-gateway-only routing: the top-level flag or the models block.
pub fn managed_asksage_only(mc: Option<&ManagedConfig>) -> bool {
    on(mc, &["asksageOnly"]) || on(mc, &["models", "asksageOnly"])
}

/// Whether exec requires runtime isolation (ADR-0157).
pub fn managed_require_isolation(mc: Option<&ManagedConfig>) -> bool {
    on(mc, &["security", "exec", "requireIsolation"])
}

/// Whether this one config requires FIPS crypto. The enforced requirement is [`LoadedPolicy::fips_by`].
pub fn managed_require_fips(mc: Option<&ManagedConfig>) -> bool {
    on(mc, &["security", "crypto", "requireFips"])
}

/// Whether policy keeps the Windows sandbox switch on.
pub fn managed_sandbox_locks_on(mc: Option<&ManagedConfig>) -> bool {
    managed_require_isolation(mc)
        || mc.and_then(|m| m.switch(&["security", "sandbox", "allowUserOff"])) == Some(false)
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

/// A policy number floored into `1..=ceiling`; an absent one keeps the ceiling.
fn limit(v: Option<&Value>, ceiling: u64) -> u64 {
    let Some(n) = v.and_then(Value::as_f64) else {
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

/// The attachment policy (ADR-0598): a policy can only tighten.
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

/// Days a staged attachment is kept before the sweeper deletes it, or `None` to delete nothing: a policy that cannot be
/// used may ask for a longer time, and a repair does not bring a deleted copy back.
pub fn attachment_retention_days(policy: &Policy) -> Option<u32> {
    match policy {
        Policy::Unusable { .. } => None,
        policy => Some(managed_attachment_policy(policy.config()).retention_days),
    }
}

/// The org's MCP catalog, normalized (ADR-0616).
pub fn managed_mcp_catalog(mc: Option<&ManagedConfig>) -> Vec<McpCatalogEntry> {
    mc.and_then(|m| m.get(&["mcpCatalog"]))
        .map(|c| normalize_org_catalog(&c.into()))
        .unwrap_or_default()
}

/// Does the policy list its own MCP servers? Then Quick connect shows those only, also when no entry is usable.
pub fn managed_mcp_listed(mc: Option<&ManagedConfig>) -> bool {
    mc.and_then(|m| m.get(&["mcpCatalog"]))
        .and_then(Value::as_array)
        .is_some_and(|c| !c.is_empty())
}

/// Whether users and the agent may not add sandbox folders.
pub fn managed_sandbox_folders_locked(mc: Option<&ManagedConfig>) -> bool {
    on(mc, &["security", "sandbox", "lockUserFolders"])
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

/// The policy folder lists, trimmed.
pub fn managed_sandbox_folders(mc: Option<&ManagedConfig>) -> SandboxFolders {
    let trimmed = |key| {
        strings(mc, &["security", "sandbox", key])
            .map(|x| js_trim(x).to_owned())
            .collect()
    };
    SandboxFolders {
        read: trimmed("readFolders"),
        read_write: trimmed("readWriteFolders"),
    }
}

/// The folder-browser and workspace roots (ADR-0103), or `None` when unrestricted.
pub fn managed_workspace_roots(mc: Option<&ManagedConfig>) -> Option<Vec<String>> {
    let roots: Vec<String> = strings(mc, &["workspaceRoots"])
        .map(str::to_owned)
        .collect();
    (!roots.is_empty()).then_some(roots)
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

/// A managed count: unset is no cap, one below 0 is 0.
fn managed_count(v: Option<&Value>) -> Option<u64> {
    let n = v.and_then(Value::as_f64)?;
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a float to integer cast saturates, below 0 too"
    )]
    let n = n.floor() as u64;
    Some(n)
}

/// The job policy. External wake is off unless the organization or the user turned it on.
pub fn managed_jobs_policy(mc: Option<&ManagedConfig>) -> JobsPolicy {
    let switch = |key| mc.and_then(|m| m.switch(&["jobs", key]));
    let wake = switch("allowExternalWake");
    JobsPolicy {
        enabled: switch("enabled") != Some(false),
        allow_external_wake: wake == Some(true),
        external_wake_forced_off: wake == Some(false),
        max_auto_tier: mc
            .and_then(|m| m.get(&["jobs", "maxAutoTier"]))
            .and_then(RiskTier::from_value),
        max_armed: managed_count(mc.and_then(|m| m.get(&["jobs", "maxArmed"]))),
        lock: switch("lock") == Some(true),
    }
}

/// Whether a scheduled job may turn its lane's auto-approve on: only when no ceiling (jobs, loop, exec) is below T4.
pub fn job_auto_allowed(mc: Option<&ManagedConfig>) -> bool {
    let exec = mc.and_then(ManagedConfig::exec_policy);
    [
        managed_jobs_policy(mc).max_auto_tier,
        mc.and_then(ManagedConfig::loop_max_auto_tier),
        exec.and_then(|e| e.max_auto_tier),
    ]
    .into_iter()
    .flatten()
    .all(|max| max == RiskTier::T4)
}

/// The cap on concurrent Fleet lanes, `None` when unset.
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

/// Whether an allowlist entry covers `host:port`. An entry without a port covers every port.
fn covers(entry: &str, host: &str, port: f64) -> bool {
    let (want, want_port) = split_host_port(entry);
    #[expect(
        clippy::float_cmp,
        reason = "ports are whole numbers, compared exactly"
    )]
    let port_ok = want_port.is_none_or(|p| p == port);
    !want.is_empty() && want == bare_host(host) && port_ok
}

/// Whether the user may host the embedded relay at all.
pub fn collab_serve_allowed(mc: Option<&ManagedConfig>) -> bool {
    mc.and_then(|m| m.switch(&["collab", "allowServe"])) != Some(false)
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
    let org = mc.map_or("your organization", ManagedConfig::org_or_default);
    if !collab_serve_allowed(mc) {
        return Err(RelayRefused(format!(
            "hosting a collaboration relay is disabled by {org}"
        )));
    }
    if matches!(bare_host(host).as_str(), "127.0.0.1" | "::1" | "localhost") {
        return Ok(());
    }
    let mut binds = strings(mc, &["collab", "allowedBinds"]).peekable();
    if binds.peek().is_some() {
        return if binds.any(|e| covers(e, host, f64::from(port))) {
            Ok(())
        } else {
            Err(RelayRefused(format!(
                "bind {host}:{port} is not in the managed relay allowlist ({org})"
            )))
        };
    }
    if mc.is_some() {
        return Err(RelayRefused(format!(
            "binding the relay to a non-localhost address requires an admin allowlist ({org})"
        )));
    }
    Ok(())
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
    let mut allowed = strings(mc, &["collab", "allowedRelays"]).peekable();
    if allowed.peek().is_none() {
        return Ok(());
    }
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
    if allowed.any(|e| covers(e, &host, f64::from(port))) {
        return Ok(());
    }
    Err(RelayRefused(format!(
        "relay {host} is not in the approved relay list ({})",
        mc.map_or("your organization", ManagedConfig::org_or_default)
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
    let locked = |path: &[&str]| on(mc, path);
    ManagedLocks {
        exec: locked(&["security", "exec", "lock"]),
        egress: locked(&["security", "egress", "lock"]),
        r#loop: locked(&["security", "loop", "lock"]),
        models: locked(&["models", "lock"]) || managed_asksage_only(mc),
        collab: locked(&["collab", "lock"]) || !collab_serve_allowed(mc),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixed_windows_folder_comes_before_the_one_the_environment_names() {
        let here = std::env::temp_dir();
        let named = || Some("named".into());
        assert_eq!(windows_folder(&here, named()), here);
        let missing = here.join("lucid-no-such-folder");
        assert_eq!(windows_folder(&missing, named()), Path::new("named"));
        assert_eq!(windows_folder(&missing, None), missing);
    }

    #[cfg(unix)]
    #[test]
    fn a_policy_file_whose_name_is_not_text_cannot_be_used() {
        use std::os::unix::ffi::OsStringExt as _;
        let name = std::ffi::OsString::from_vec(b"/nonexistent/\xff.json".to_vec());
        let loaded = load_policy(&PolicySources {
            machine: PathBuf::from("/nonexistent/machine.json"),
            variable: Some(name.into()),
            registry: GroupPolicy::Absent,
        });
        assert!(matches!(loaded.policy, Policy::Unusable { .. }));
        assert!(managed_require_isolation(loaded.policy.config()));
    }
}
