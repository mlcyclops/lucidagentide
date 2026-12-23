// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/network_whitelist.ts`: the user-authored network whitelist (matching, verdict, store edits).

use crate::json::Value;
use crate::jsutil::{Json, WS_CLASS, js_to_number, js_trim};
use crate::lockdown_route::{strip_brackets, url_scheme_host};
use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};

/// On-disk schema version written by `save_whitelist`.
pub const WHITELIST_SCHEMA_VERSION: u32 = 1;

macro_rules! closed_enum {
    ($(#[$doc:meta])* $name:ident { $($(#[$vdoc:meta])* $v:ident = $s:literal),+ }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
        pub enum $name { $($(#[$vdoc])* $v),+ }
        impl $name {
            /// Every variant, in declaration order.
            pub const ALL: &'static [$name] = &[$($name::$v),+];
            /// The TS string literal for this variant.
            pub fn as_str(&self) -> &'static str { match self { $($name::$v => $s),+ } }
        }
        impl std::str::FromStr for $name {
            type Err = ();
            fn from_str(s: &str) -> Result<Self, ()> { match s { $($s => Ok($name::$v),)+ _ => Err(()) } }
        }
    };
}

closed_enum!(
    /// How widely a whitelist entry applies.
    TrustScope {
        /// Everywhere.
        Always = "always",
        /// Only inside the entry's project.
        Project = "project",
        /// Only during an agent loop.
        Loop = "loop"
    }
);
closed_enum!(
    /// Credential kind referenced by an `AuthRef`.
    AuthKind {
        /// JSON Web Token.
        Jwt = "jwt",
        /// `OAuth` token.
        Oauth = "oauth",
        /// SAML assertion.
        Saml = "saml",
        /// PEM key or certificate.
        Pem = "pem",
        /// API key.
        Apikey = "apikey",
        /// HTTP basic auth.
        Basic = "basic"
    }
);
closed_enum!(
    /// Network zone of a whitelisted target.
    NetZone {
        /// Internal network.
        Internal = "internal",
        /// Public internet.
        External = "external"
    }
);
closed_enum!(
    /// Whether an entry pattern is a domain or an IP/CIDR.
    EntryKind {
        /// Domain name or `*.` wildcard.
        Domain = "domain",
        /// IPv4 address or CIDR.
        Ip = "ip"
    }
);

/// Reference to a credential stored in the vault (never the secret itself).
#[derive(Debug, Clone, PartialEq)]
pub struct AuthRef {
    /// Credential kind.
    pub kind: AuthKind,
    /// Vault key holding the secret.
    pub vault_ref: String,
    /// Optional username.
    pub username: Option<String>,
    /// Optional header name the credential goes in.
    pub header: Option<String>,
    /// Optional free-text note.
    pub note: Option<String>,
}

/// One user-authored whitelist entry.
#[derive(Debug, Clone, PartialEq)]
pub struct WhitelistEntry {
    /// Stable entry id.
    pub id: String,
    /// Domain or IP pattern.
    pub kind: EntryKind,
    /// Pattern text (domain, `*.` wildcard, IP or CIDR).
    pub pattern: String,
    /// Network zone.
    pub zone: NetZone,
    /// Where the entry applies.
    pub scope: TrustScope,
    /// Project path for `TrustScope::Project`.
    pub project: Option<String>,
    /// Maximum calls allowed, if limited.
    pub call_budget: Option<f64>,
    /// Optional credential reference.
    pub auth: Option<AuthRef>,
    /// Epoch millis when added.
    pub added_at: Option<f64>,
}

impl WhitelistEntry {
    /// Entry with the required fields and every optional field unset.
    pub fn new(id: &str, kind: EntryKind, pattern: &str, zone: NetZone, scope: TrustScope) -> Self {
        WhitelistEntry {
            id: id.into(),
            kind,
            pattern: pattern.into(),
            zone,
            scope,
            project: None,
            call_budget: None,
            auth: None,
            added_at: None,
        }
    }
}

/// Global egress posture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EgressPosture {
    /// Allow all egress regardless of the whitelist.
    pub allow_all: bool,
    /// Allow the web search tool.
    pub allow_web_search: bool,
}

/// Posture used when the store has none.
pub const DEFAULT_POSTURE: EgressPosture = EgressPosture {
    allow_all: true,
    allow_web_search: true,
};

/// `Partial<EgressPosture>`: None = key absent.
#[derive(Debug, Clone, Copy, Default)]
pub struct PartialEgressPosture {
    /// New `allow_all`, if set.
    pub allow_all: Option<bool>,
    /// New `allow_web_search`, if set.
    pub allow_web_search: Option<bool>,
}

/// The whole persisted whitelist.
#[derive(Debug, Clone, PartialEq)]
pub struct WhitelistStore {
    /// Schema version.
    pub version: u32,
    /// Entries in insertion order.
    pub entries: Vec<WhitelistEntry>,
    /// Egress posture.
    pub posture: EgressPosture,
}

/// Caller context used to filter scoped entries.
#[derive(Debug, Clone, Default)]
pub struct WhitelistContext {
    /// Current project path.
    pub project: Option<String>,
    /// True inside an agent loop.
    pub r#loop: Option<bool>,
}

/// A fresh store with no entries and the default posture.
pub fn empty_store() -> WhitelistStore {
    WhitelistStore {
        version: WHITELIST_SCHEMA_VERSION,
        entries: Vec::new(),
        posture: DEFAULT_POSTURE,
    }
}

// ---- host / ip primitives ---------------------------------------------------------------------

/// Lowercase host of a URL or a bare host, port stripped; None if nothing host-like.
/// Quirk kept: a bare "host:port" parses as a URL with an empty hostname and yields None; the
/// fallback pattern can return Some("") (e.g. "[").
///
/// # Panics
///
/// Never in practice: the fallback regex is a constant and always compiles.
pub fn normalize_host(target: &str) -> Option<String> {
    static R: LazyLock<Regex> = LazyLock::new(|| {
        #[expect(clippy::unwrap_used, reason = "constant pattern, always valid")]
        Regex::new(&format!(
            "^(?:[A-Za-z][A-Za-z0-9+.-]*://)?([^/:{WS_CLASS}]+)"
        ))
        .unwrap()
    });
    if target.is_empty() {
        return None;
    }
    let t = js_trim(target);
    if let Some((_, h)) = url_scheme_host(t) {
        let h = strip_brackets(&h.to_lowercase());
        return (!h.is_empty()).then_some(h);
    }
    R.captures(t).map(|m| strip_brackets(&m[1].to_lowercase()))
}

/// True if `host` is a dotted-quad IPv4 address.
pub fn is_ipv4(host: &str) -> bool {
    ipv4_to_int(host).is_some()
}

/// Parse a strict dotted-quad IPv4 address to its 32-bit value.
pub fn ipv4_to_int(ip: &str) -> Option<u32> {
    let parts: Vec<&str> = js_trim(ip).split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut n: u64 = 0;
    for p in parts {
        if !(1..=3).contains(&p.len()) || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let v: u64 = p.parse().ok()?;
        if v > 255 {
            return None;
        }
        n = n * 256 + v;
    }
    // Four octets each <= 255 always fit in u32, so this never fails.
    u32::try_from(n).ok()
}

/// True if `host` is an IPv4 address equal to `pattern` or inside the `pattern` CIDR.
pub fn match_ip(pattern: &str, host: &str) -> bool {
    let Some(host_int) = ipv4_to_int(host) else {
        return false;
    };
    let p = js_trim(pattern);
    let Some(slash) = p.find('/') else {
        return ipv4_to_int(p) == Some(host_int);
    };
    let base = ipv4_to_int(&p[..slash]);
    let bits = js_to_number(&p[slash + 1..]);
    let Some(base) = base else { return false };
    if bits.fract() != 0.0 || !(0.0..=32.0).contains(&bits) {
        return false;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::as_conversions,
        reason = "bits is checked above to be an integer in 0..=32"
    )]
    let bits = bits as u32;
    if bits == 0 {
        return true;
    }
    let mask: u32 = if bits == 32 {
        u32::MAX
    } else {
        u32::MAX << (32 - bits)
    };
    base & mask == host_int & mask
}

/// True if `host` equals `pattern`, or matches a `*.suffix` wildcard (apex included).
pub fn match_domain(pattern: &str, host: &str) -> bool {
    let pl = js_trim(pattern).to_lowercase();
    let pat = pl.strip_prefix('.').unwrap_or(&pl);
    let h = js_trim(host).to_lowercase();
    if pat.is_empty() || h.is_empty() {
        return false;
    }
    if let Some(suffix) = pat.strip_prefix("*.") {
        if suffix.is_empty() {
            return false;
        }
        return h == suffix || h.ends_with(&format!(".{suffix}"));
    }
    h == pat
}

// ---- verdict ----------------------------------------------------------------------------------

/// Normalize a project path for comparison: trimmed, trailing slashes dropped, lowercased.
pub fn norm_project(p: &str) -> String {
    js_trim(p).trim_end_matches(['\\', '/']).to_lowercase()
}

/// First entry in `store` that allows `target` under `ctx`.
pub fn whitelist_match<'a>(
    store: Option<&'a WhitelistStore>,
    target: &str,
    ctx: &WhitelistContext,
) -> Option<&'a WhitelistEntry> {
    let host = normalize_host(target).filter(|h| !h.is_empty())?;
    let entries = &store?.entries;
    // TS: `ctx.project ? normProject(..) : null`, then `!proj`: empty after normalizing is none.
    let proj = ctx
        .project
        .as_deref()
        .filter(|p| !p.is_empty())
        .map(norm_project)
        .filter(|p| !p.is_empty());
    for e in entries {
        match e.scope {
            TrustScope::Project => {
                let ok = match (&proj, e.project.as_deref().filter(|p| !p.is_empty())) {
                    (Some(p), Some(ep)) => norm_project(ep) == *p,
                    _ => false,
                };
                if !ok {
                    continue;
                }
            }
            TrustScope::Loop => {
                if ctx.r#loop != Some(true) {
                    continue;
                }
            }
            TrustScope::Always => {}
        }
        let ok = if e.kind == EntryKind::Ip {
            match_ip(&e.pattern, &host)
        } else {
            match_domain(&e.pattern, &host)
        };
        if ok {
            return Some(e);
        }
    }
    None
}

/// Outcome of a whitelist check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum WhitelistVerdict {
    /// A whitelist entry matched.
    Allow,
    /// No entry matched.
    None,
}

impl WhitelistVerdict {
    /// The TS string literal for this verdict.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::None => "none",
        }
    }
}

/// `Allow` if any entry matches `target`, else `None`.
pub fn whitelist_verdict(
    store: Option<&WhitelistStore>,
    target: &str,
    ctx: &WhitelistContext,
) -> WhitelistVerdict {
    if whitelist_match(store, target, ctx).is_some() {
        WhitelistVerdict::Allow
    } else {
        WhitelistVerdict::None
    }
}

/// True if `used` calls is still under `budget` (no budget means unlimited).
pub fn within_call_budget(used: f64, budget: Option<f64>) -> bool {
    match budget {
        None => true,
        Some(b) => used < b,
    }
}

// ---- pure store edits -------------------------------------------------------------------------

/// Typed-entry cleaning shared by the JSON and struct paths (TS sanitizeEntry).
fn clean_entry(mut e: WhitelistEntry) -> Option<WhitelistEntry> {
    e.pattern = js_trim(&e.pattern).to_string();
    if e.id.is_empty() || e.pattern.is_empty() {
        return None;
    }
    e.call_budget = e
        .call_budget
        .filter(|b| b.is_finite() && *b >= 0.0)
        .map(f64::floor);
    e.auth = e.auth.filter(|a| !a.vault_ref.is_empty());
    Some(e)
}

fn str_of(o: &Value, k: &str) -> Option<String> {
    o.get(k)?.as_str().map(str::to_string)
}

fn sanitize_entry(v: &Value) -> Option<WhitelistEntry> {
    if !v.is_object() {
        return None;
    }
    let pick = |k: &str| str_of(v, k);
    let kind = if pick("kind").as_deref() == Some("ip") {
        EntryKind::Ip
    } else {
        EntryKind::Domain
    };
    let zone = if pick("zone").as_deref() == Some("internal") {
        NetZone::Internal
    } else {
        NetZone::External
    };
    let scope = pick("scope")
        .and_then(|s| s.parse().ok())
        .unwrap_or(TrustScope::Always);
    let auth = v.get("auth").filter(|a| a.is_object()).and_then(|a| {
        let kind: AuthKind = str_of(a, "kind")?.parse().ok()?;
        let vault_ref = str_of(a, "vaultRef").filter(|r| !r.is_empty())?;
        Some(AuthRef {
            kind,
            vault_ref,
            username: str_of(a, "username"),
            header: str_of(a, "header"),
            note: str_of(a, "note"),
        })
    });
    clean_entry(WhitelistEntry {
        id: pick("id").unwrap_or_default(),
        kind,
        pattern: pick("pattern").unwrap_or_default(),
        zone,
        scope,
        project: pick("project"),
        call_budget: v.get("callBudget").and_then(Value::as_f64),
        auth,
        added_at: v.get("addedAt").and_then(Value::as_f64),
    })
}

/// Read a posture from JSON, defaulting each missing or non-boolean key.
pub fn sanitize_posture(raw: &Value) -> EgressPosture {
    let b = |k: &str, d: bool| raw.get(k).and_then(Value::as_bool).unwrap_or(d);
    EgressPosture {
        allow_all: b("allowAll", DEFAULT_POSTURE.allow_all),
        allow_web_search: b("allowWebSearch", DEFAULT_POSTURE.allow_web_search),
    }
}

/// Coerce arbitrary parsed JSON into a valid store, dropping entries that cannot be validated.
pub fn sanitize_store(raw: &Value) -> WhitelistStore {
    let entries = raw
        .get("entries")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(sanitize_entry).collect())
        .unwrap_or_default();
    WhitelistStore {
        version: WHITELIST_SCHEMA_VERSION,
        entries,
        posture: sanitize_posture(raw.get("posture").unwrap_or(&Value::Null)),
    }
}

/// Copy of `store` with the keys present in `patch` applied to its posture.
pub fn set_posture(store: &WhitelistStore, patch: &PartialEgressPosture) -> WhitelistStore {
    WhitelistStore {
        version: WHITELIST_SCHEMA_VERSION,
        entries: store.entries.clone(),
        posture: EgressPosture {
            allow_all: patch.allow_all.unwrap_or(store.posture.allow_all),
            allow_web_search: patch
                .allow_web_search
                .unwrap_or(store.posture.allow_web_search),
        },
    }
}

/// Copy of `store` with `entry` cleaned and appended, replacing any entry with the same id; invalid entries are ignored.
pub fn upsert_entry(store: &WhitelistStore, entry: &WhitelistEntry) -> WhitelistStore {
    let posture = store.posture;
    match clean_entry(entry.clone()) {
        None => WhitelistStore {
            version: WHITELIST_SCHEMA_VERSION,
            entries: store.entries.clone(),
            posture,
        },
        Some(clean) => {
            let mut entries: Vec<WhitelistEntry> = store
                .entries
                .iter()
                .filter(|e| e.id != clean.id)
                .cloned()
                .collect();
            entries.push(clean);
            WhitelistStore {
                version: WHITELIST_SCHEMA_VERSION,
                entries,
                posture,
            }
        }
    }
}

/// Copy of `store` without the entry whose id is `id`.
pub fn remove_entry(store: &WhitelistStore, id: &str) -> WhitelistStore {
    WhitelistStore {
        version: WHITELIST_SCHEMA_VERSION,
        entries: store
            .entries
            .iter()
            .filter(|e| e.id != id)
            .cloned()
            .collect(),
        posture: store.posture,
    }
}

// ---- thin persistence -------------------------------------------------------------------------

/// `~/.omp/lucid-whitelist.json` (OS home dir, as node `homedir()`).
pub fn default_whitelist_path() -> Option<PathBuf> {
    Some(
        crate::jsutil::os_home_dir()?
            .join(".omp")
            .join("lucid-whitelist.json"),
    )
}

/// Load and sanitize the store at `path`; missing or invalid files yield an empty store.
pub fn load_whitelist(path: &Path) -> WhitelistStore {
    // Windows refuses the read for a moment while the file is being replaced; that must not read
    // as an empty list.
    let Ok(bytes) = lucid_base::atomic_file::with_retry(|| std::fs::read(path)) else {
        return empty_store();
    };
    match Value::parse(&String::from_utf8_lossy(&bytes)) {
        Ok(v) => sanitize_store(&v),
        Err(_) => empty_store(),
    }
}

fn opt_str(o: &mut Vec<(&'static str, Json)>, k: &'static str, v: Option<&String>) {
    if let Some(s) = v {
        o.push((k, Json::Str(s.clone())));
    }
}

fn store_json(store: &WhitelistStore) -> Json {
    let entries = store
        .entries
        .iter()
        .map(|e| {
            let mut o: Vec<(&'static str, Json)> = vec![
                ("id", Json::Str(e.id.clone())),
                ("kind", Json::Str(e.kind.as_str().into())),
                ("pattern", Json::Str(e.pattern.clone())),
                ("zone", Json::Str(e.zone.as_str().into())),
                ("scope", Json::Str(e.scope.as_str().into())),
            ];
            opt_str(&mut o, "project", e.project.as_ref());
            if let Some(b) = e.call_budget {
                o.push(("callBudget", Json::Num(b)));
            }
            if let Some(a) = e.added_at {
                o.push(("addedAt", Json::Num(a)));
            }
            if let Some(a) = &e.auth {
                let mut ao: Vec<(&'static str, Json)> = vec![
                    ("kind", Json::Str(a.kind.as_str().into())),
                    ("vaultRef", Json::Str(a.vault_ref.clone())),
                ];
                opt_str(&mut ao, "username", a.username.as_ref());
                opt_str(&mut ao, "header", a.header.as_ref());
                opt_str(&mut ao, "note", a.note.as_ref());
                o.push(("auth", Json::Obj(ao)));
            }
            Json::Obj(o)
        })
        .collect();
    Json::Obj(vec![
        ("version", Json::Num(f64::from(WHITELIST_SCHEMA_VERSION))),
        ("entries", Json::Arr(entries)),
        (
            "posture",
            Json::Obj(vec![
                ("allowAll", Json::Bool(store.posture.allow_all)),
                ("allowWebSearch", Json::Bool(store.posture.allow_web_search)),
            ]),
        ),
    ])
}

/// Held across every write, and by [`update_whitelist`] from its load on, or two updates at once
/// each drop the other's entries. Another process is not kept out, as in TS.
static ONE_WRITER: Mutex<()> = Mutex::new(());

/// Load the store at `path`, change it and save it as one step within this process. `change` must
/// not write a whitelist itself: that would wait for this call for ever.
pub fn update_whitelist(path: &Path, change: impl FnOnce(WhitelistStore) -> WhitelistStore) {
    let _one = ONE_WRITER.lock().unwrap_or_else(PoisonError::into_inner);
    write_whitelist(path, &change(load_whitelist(path)));
}

/// Best-effort write (JSON, 2-space indent), mode 0600 where supported; errors are swallowed. To
/// change what is there, use [`update_whitelist`].
pub fn save_whitelist(path: &Path, store: &WhitelistStore) {
    let _one = ONE_WRITER.lock().unwrap_or_else(PoisonError::into_inner);
    write_whitelist(path, store);
}

/// Through a temp file and a rename, so a reader sees the old list or the new one. A symlink is
/// followed to its target. The caller holds [`ONE_WRITER`].
fn write_whitelist(path: &Path, store: &WhitelistStore) {
    let clean = WhitelistStore {
        version: WHITELIST_SCHEMA_VERSION,
        entries: store
            .entries
            .iter()
            .filter_map(|e| clean_entry(e.clone()))
            .collect(),
        posture: store.posture,
    };
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let _ = lucid_base::atomic_file::write_atomic(&target, store_json(&clean).pretty().as_bytes());
}
