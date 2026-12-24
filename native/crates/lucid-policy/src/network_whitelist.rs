// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/network_whitelist.ts` (ADR-0106, ADR-0843): the host of a target, host lists, the user-authored
//! network whitelist and the store files.

use crate::fsread::{FileRead, read_policy};
use crate::json::Value;
use crate::jsutil::{Json, js_trim, utf16_len};
use crate::lockdown_route::{strip_brackets, url_scheme_host};
use crate::managed_config::{ManagedEgressPolicy, PolicyList};
use std::borrow::Cow;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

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
    /// The file is present but could not be read: every host asks. Set on load and kept by the store edits, so
    /// the next save keeps a copy of the old text; never written to the file.
    pub unreadable: bool,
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
        unreadable: false,
    }
}

// ---- host / ip primitives (the one host function: egress_policy and the list checks use it) ------

/// An authority (user info, host and port) longer than this, in UTF-16 units, has no host.
pub const MAX_AUTHORITY: usize = 1024;

/// The byte index of the `:` ending a leading `scheme:`.
fn scheme_end(t: &str) -> Option<usize> {
    let colon = t.find(':')?;
    let mut scheme = t[..colon].bytes();
    (scheme.next().is_some_and(|b| b.is_ascii_alphabetic())
        && scheme.all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b)))
    .then_some(colon)
}

/// `t` up to its path, query or fragment.
fn before_path(t: &str) -> &str {
    t.find(['/', '?', '#']).map_or(t, |i| &t[..i])
}

/// The host of a web target, or `None` when it has none (such a target always asks). The URL parser decides: the
/// target as given, or with `https://` in front when it has no scheme. The host comes back lowercased, without
/// port, user info, brackets or trailing dots; IPv4 numbers become dotted quads. Only http, https, ws and wss
/// targets have a host; a local path or a target with a backslash (clients read that one differently) has none.
/// The input can come from a contained process: every step is linear.
pub fn normalize_host(target: &str) -> Option<String> {
    // The parser drops tabs and line breaks too.
    let t: Cow<'_, str> = if target.contains(['\t', '\n', '\r']) {
        Cow::Owned(target.replace(['\t', '\n', '\r'], ""))
    } else {
        Cow::Borrowed(target)
    };
    let t = js_trim(&t);
    if t.is_empty() || t.starts_with(['~', '/']) || t.contains('\\') {
        return None;
    }
    let scheme = scheme_end(t);
    let head = before_path(t);
    let authority = before_path(match scheme.map(|i| &t[i + 1..]) {
        Some(rest) if rest.starts_with('/') => rest.trim_start_matches('/'),
        _ => t,
    });
    if utf16_len(head).max(utf16_len(authority)) > MAX_AUTHORITY {
        return None;
    }
    // Bare IPv6.
    if t.bytes()
        .all(|b| b.is_ascii_hexdigit() || b == b'.' || b == b':')
        && t.bytes().filter(|b| *b == b':').nth(1).is_some()
    {
        return parsed_host(&format!("https://[{t}]"));
    }
    // `localhost:3000` and `example.com:8443` are a host and a port; any other `name:` is a scheme.
    let bare = head.split_once(':').is_none_or(|(name, port)| {
        head.starts_with('[')
            || ((name.contains('.') || name.eq_ignore_ascii_case("localhost"))
                && port.bytes().all(|b| b.is_ascii_digit()))
    });
    if bare {
        return parsed_host(&format!("https://{t}"));
    }
    scheme.and_then(|_| parsed_host(t))
}

fn parsed_host(url: &str) -> Option<String> {
    let (scheme, host) = url_scheme_host(url)?;
    if !matches!(scheme.as_str(), "http" | "https" | "ws" | "wss") {
        return None;
    }
    let h = strip_brackets(&host);
    let kept = h.trim_end_matches('.');
    if kept.is_empty() {
        None
    } else if kept.len() == h.len() {
        Some(h)
    } else {
        // A number left without its dots is an address.
        parsed_host(&format!("https://{kept}"))
    }
}

/// The IPv4 address a host stands for: itself, or the one inside `::ffff:0:0/96` or `64:ff9b::/96` (NAT64).
pub fn ipv4_of(host: &str) -> Option<Cow<'_, str>> {
    if is_ipv4(host) {
        return Some(Cow::Borrowed(host));
    }
    let groups: [u32; 8] = ipv6_groups(host)?.try_into().ok()?;
    let (prefix, [high, low]) = (&groups[..6], [groups[6], groups[7]]);
    let mapped = prefix == [0, 0, 0, 0, 0, 0xffff];
    let nat64 = prefix == [0x64, 0xff9b, 0, 0, 0, 0];
    ((mapped || nat64) && high <= 0xffff && low <= 0xffff).then(|| {
        Cow::Owned(format!(
            "{}.{}.{}.{}",
            high >> 8,
            high & 255,
            low >> 8,
            low & 255
        ))
    })
}

/// The groups of an IPv6 host as [`normalize_host`] spells it; `None` for a host without a `:`. A group that is not
/// hex reads as `u32::MAX`, which is in no range.
pub fn ipv6_groups(host: &str) -> Option<Vec<u32>> {
    if !host.contains(':') {
        return None;
    }
    let read = |half: Option<&str>| -> Vec<u32> {
        half.filter(|h| !h.is_empty()).map_or_else(Vec::new, |h| {
            h.split(':')
                .map(|x| u32::from_str_radix(x, 16).unwrap_or(u32::MAX))
                .collect()
        })
    };
    let mut halves = host.split("::");
    let mut groups = read(halves.next());
    let right = read(halves.next());
    groups.resize(
        groups.len() + 8_usize.saturating_sub(groups.len() + right.len()),
        0,
    );
    groups.extend(right);
    Some(groups)
}

/// Addresses and names that serve a cloud machine's own credentials, as the vendors document them.
const METADATA_HOSTS: [&str; 10] = [
    "169.254.169.254", // AWS EC2; also Google, Azure and Oracle
    "fd00:ec2::254",   // AWS EC2
    "169.254.170.2",   // AWS ECS tasks
    "169.254.170.23",  // AWS EKS pods
    "fd00:ec2::23",    // AWS EKS pods
    "metadata.google.internal",
    "metadata.goog",
    "fd20:ce::254",       // Google
    "fd00:c1::a9fe:a9fe", // Oracle
    "100.100.100.200",    // Alibaba
];

/// A cloud metadata service: only an exact entry of the user allows it.
pub fn is_metadata_host(host: &str) -> bool {
    let v4 = ipv4_of(host);
    METADATA_HOSTS.contains(&v4.as_deref().unwrap_or(host))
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

/// Is `host` the single IP `pattern`, or inside the IPv4 CIDR block it names? An IPv6 host that carries an IPv4
/// address counts as that address. CIDR blocks are IPv4-only.
pub fn match_ip(pattern: &str, host: &str) -> bool {
    let v4 = ipv4_of(host);
    let p = js_trim(pattern);
    let Some((base, bits)) = p.split_once('/') else {
        let Some(one) = normalize_host(p) else {
            return false;
        };
        return match &v4 {
            Some(v4) => ipv4_of(&one).as_ref() == Some(v4),
            None => host.contains(':') && one == host,
        };
    };
    let (Some(host_int), Some(base)) = (v4.as_deref().and_then(ipv4_to_int), ipv4_to_int(base))
    else {
        return false;
    };
    if !(1..=2).contains(&bits.len()) || !bits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    match bits.parse::<u32>() {
        Ok(0) => true, // /0 = everything
        Ok(bits @ 1..=32) => {
            let mask = u32::MAX << (32 - bits);
            base & mask == host_int & mask
        }
        _ => false,
    }
}

/// One entry of a host list: a host, or an IPv4 CIDR block.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain data mirrored from the TS interface"
)]
pub struct HostEntry {
    /// The host; empty for a block.
    pub host: String,
    /// Written `*.name`, so it covers subdomains.
    pub sub: bool,
    /// The CIDR block.
    pub cidr: Option<String>,
}

/// Reads a host-list entry with the host function: a leading `*.` or `.`, a port and a scheme are accepted.
/// `None` when it cannot be read.
pub fn parse_host_entry(raw: &str) -> Option<HostEntry> {
    let text = js_trim(raw);
    let sub = text.starts_with("*.");
    let t = text
        .strip_prefix("*.")
        .or_else(|| text.strip_prefix('.'))
        .unwrap_or(text);
    if t.is_empty() || t.starts_with(['~', '\\', '/']) {
        return None;
    }
    let has_scheme = scheme_end(t).is_some_and(|i| t[i + 1..].starts_with("//"));
    // An address with a slash is a block, not a path.
    if !has_scheme
        && let Some((address, _)) = t.split_once('/')
        && let Some(base) = normalize_host(address)
        && (is_ipv4(&base) || base.contains(':'))
    {
        return (!sub && match_ip(t, &base)).then(|| HostEntry {
            host: String::new(),
            sub: false,
            cidr: Some(t.to_owned()),
        });
    }
    let host = normalize_host(t).or_else(|| {
        // `build01:443`
        (!has_scheme)
            .then(|| normalize_host(&format!("https://{t}")))
            .flatten()
    })?;
    let name = host.contains(':')
        || host.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
        });
    name.then_some(HostEntry {
        host,
        sub,
        cidr: None,
    })
}

/// Does the entry cover this (normalized) host? `subdomains` is for the deny and always-ask lists, where every
/// entry covers its subdomains.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "signature mirrors TS entryCovers"
)]
pub fn entry_covers(e: &HostEntry, host: &str, subdomains: bool) -> bool {
    if let Some(cidr) = &e.cidr {
        return match_ip(cidr, host);
    }
    if host == e.host {
        return true;
    }
    let v4 = ipv4_of(host);
    if v4.is_some() && v4 == ipv4_of(&e.host) {
        return true;
    }
    (e.sub || subdomains)
        && host
            .strip_suffix(e.host.as_str())
            .is_some_and(|rest| rest.ends_with('.'))
}

/// May this allow entry open this host? A metadata host needs an entry for exactly that host.
pub fn entry_allows(e: &HostEntry, host: &str) -> bool {
    entry_covers(e, host, false) && !(is_metadata_host(host) && (e.sub || e.cidr.is_some()))
}

/// Does `host` match a domain pattern? `*.example.com` matches example.com and any subdomain; an exact pattern
/// matches only itself. A leading dot is tolerated.
pub fn match_domain(pattern: &str, host: &str) -> bool {
    parse_host_entry(pattern).is_some_and(|e| e.cidr.is_none() && entry_allows(&e, host))
}

// ---- managed host lists -----------------------------------------------------------------------

/// What the managed host lists have against a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum ManagedHostProblem {
    /// A list cannot be read.
    Unreadable,
    /// The deny list covers the host.
    Denied,
    /// An allow list is set and does not cover the host.
    NotListed,
}

impl ManagedHostProblem {
    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unreadable => "unreadable",
            Self::Denied => "denied",
            Self::NotListed => "not-listed",
        }
    }
}

/// Both managed host lists, read whole.
pub(crate) struct ManagedLists {
    denied: Vec<HostEntry>,
    allowed: Vec<HostEntry>,
}

impl ManagedLists {
    /// Blank entries are skipped; `None` when a list or any entry cannot be read.
    pub(crate) fn read(managed: &ManagedEgressPolicy) -> Option<Self> {
        let list = |l: &PolicyList| match l {
            PolicyList::Unset => Some(Vec::new()),
            PolicyList::Strings(v) => v
                .iter()
                .filter(|h| !js_trim(h).is_empty())
                .map(|h| parse_host_entry(h))
                .collect(),
            PolicyList::Malformed => None,
        };
        Some(Self {
            denied: list(&managed.denied_hosts)?,
            allowed: list(&managed.allowed_hosts)?,
        })
    }

    /// A denied entry covers its subdomains; an allowed entry is exact unless written `*.name`.
    pub(crate) fn problem(&self, target: &str) -> Option<ManagedHostProblem> {
        if self.denied.is_empty() && self.allowed.is_empty() {
            return None;
        }
        let Some(host) = normalize_host(target) else {
            return Some(ManagedHostProblem::NotListed);
        };
        if self.denied.iter().any(|e| entry_covers(e, &host, true)) {
            return Some(ManagedHostProblem::Denied);
        }
        (!self.allowed.is_empty() && !self.allowed.iter().any(|e| entry_covers(e, &host, false)))
            .then_some(ManagedHostProblem::NotListed)
    }
}

/// True when the managed allow or deny list cannot be read: a policy like that makes every host ask.
pub fn managed_lists_unreadable(managed: Option<&ManagedEgressPolicy>) -> bool {
    managed.is_some_and(|m| ManagedLists::read(m).is_none())
}

/// The one check of a target against the managed host lists. `None` when they do not stand in the way.
pub fn managed_host_problem(
    managed: Option<&ManagedEgressPolicy>,
    target: &str,
) -> Option<ManagedHostProblem> {
    match ManagedLists::read(managed?) {
        Some(lists) => lists.problem(target),
        None => Some(ManagedHostProblem::Unreadable),
    }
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
    let host = normalize_host(target)?;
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
            match_ip(&e.pattern, &host) && !(is_metadata_host(&host) && e.pattern.contains('/'))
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
        unreadable: false,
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
        unreadable: store.unreadable,
    }
}

/// The store after an entry edit; the posture and the `unreadable` mark stay.
fn edited(store: &WhitelistStore, entries: Vec<WhitelistEntry>) -> WhitelistStore {
    WhitelistStore {
        version: WHITELIST_SCHEMA_VERSION,
        entries,
        posture: store.posture,
        unreadable: store.unreadable,
    }
}

/// Copy of `store` with `entry` cleaned and appended, replacing any entry with the same id; invalid entries are ignored.
pub fn upsert_entry(store: &WhitelistStore, entry: &WhitelistEntry) -> WhitelistStore {
    match clean_entry(entry.clone()) {
        None => edited(store, store.entries.clone()),
        Some(clean) => {
            let mut entries: Vec<WhitelistEntry> = store
                .entries
                .iter()
                .filter(|e| e.id != clean.id)
                .cloned()
                .collect();
            entries.push(clean);
            edited(store, entries)
        }
    }
}

/// Copy of `store` without the entry whose id is `id`.
pub fn remove_entry(store: &WhitelistStore, id: &str) -> WhitelistStore {
    edited(
        store,
        store
            .entries
            .iter()
            .filter(|e| e.id != id)
            .cloned()
            .collect(),
    )
}

// ---- thin persistence -------------------------------------------------------------------------

/// `~/.omp/lucid-whitelist.json` (OS home dir, as node `homedir()`); `None` with no home folder, where the live
/// functions read the store as unreadable.
pub fn default_whitelist_path() -> Option<PathBuf> {
    Some(
        crate::jsutil::os_home_dir()?
            .join(".omp")
            .join("lucid-whitelist.json"),
    )
}

/// What a store file holds.
pub(crate) enum StoreFile {
    /// No file: the default store.
    Missing,
    /// Present but not a JSON object that can be read.
    Unreadable,
    /// The object in the file.
    Object(Value),
}

/// Reads a store file with `read`, which sets the size cap. A link to nowhere is present.
pub(crate) fn read_store_file(path: &Path, read: fn(&Path) -> FileRead) -> StoreFile {
    match read(path) {
        FileRead::Text(text) => match Value::parse(&text) {
            Ok(v) if v.is_object() => StoreFile::Object(v),
            _ => StoreFile::Unreadable,
        },
        FileRead::Absent
            if path
                .symlink_metadata()
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound) =>
        {
            StoreFile::Missing
        }
        _ => StoreFile::Unreadable,
    }
}

fn folder_of(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

/// Where a store file is written: the file itself, or what it links to, so a link stays a link. A link to a
/// missing file gives that file's path. An error when the folder of a link's target cannot be found. The system
/// finds each folder: `..` after a linked folder is the parent of the folder it links to.
fn store_target(path: &Path) -> io::Result<PathBuf> {
    match std::fs::canonicalize(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        found => return found,
    }
    let Ok(link) = std::fs::read_link(path) else {
        return Ok(path.to_path_buf()); // no file yet
    };
    let folder = if link.is_absolute() {
        folder_of(&link).to_path_buf()
    } else {
        std::fs::canonicalize(folder_of(path))?.join(folder_of(&link))
    };
    let name = link
        .file_name()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    store_target(&std::fs::canonicalize(folder)?.join(name))
}

/// Copies the old text of `target` to `<path>.<time>.bad` (user-only) and says where it is.
fn keep_copy(path: &Path, target: &Path) -> io::Result<String> {
    match std::fs::metadata(target) {
        // A link to a missing file.
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok("it had no text to keep".to_owned());
        }
        Err(e) => return Err(e),
        // Opening a FIFO would block.
        Ok(meta) if !meta.is_file() => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
        Ok(_) => {}
    }
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let mut copy = path.as_os_str().to_owned();
    copy.push(format!(".{time}.bad"));
    let copy = PathBuf::from(copy);
    std::fs::copy(target, &copy)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(format!("its old text is kept in {}", copy.display()))
}

/// Replaces a store file whole (atomic, user-only). With `unreadable` (the store was loaded so, or the file cannot
/// be read now) its old text is first copied beside it; when that copy fails, the file stays as it is. `note` ends
/// the log line of such a write.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the `unreadable` mark of the store being written"
)]
#[expect(
    clippy::print_stderr,
    reason = "the TS console.error: the engine's log is its stderr"
)]
pub(crate) fn write_store_file(
    path: &Path,
    bytes: &[u8],
    unreadable: bool,
    note: &str,
) -> io::Result<()> {
    let target = store_target(path)?;
    let kept = unreadable.then(|| keep_copy(path, &target)).transpose()?;
    lucid_base::atomic_file::write_atomic(&target, bytes)?;
    if let Some(kept) = kept {
        eprintln!(
            "[egress] {} could not be read and was written new; {kept}{note}",
            path.display()
        );
    }
    Ok(())
}

/// Loads the store at `path`. A missing file is the default store; an unreadable one has no entries, both toggles
/// off, and is marked.
pub fn load_whitelist(path: &Path) -> WhitelistStore {
    match read_store_file(path, read_policy) {
        StoreFile::Missing => empty_store(),
        StoreFile::Object(v) => sanitize_store(&v),
        StoreFile::Unreadable => unreadable_store(),
    }
}

/// The store that stands for one that cannot be read: no entries, both toggles off, marked.
pub(crate) fn unreadable_store() -> WhitelistStore {
    WhitelistStore {
        posture: EgressPosture {
            allow_all: false,
            allow_web_search: false,
        },
        unreadable: true,
        ..empty_store()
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

/// Held across every write, and by [`update_whitelist`] from its load on, or two updates at once each drop the other's
/// entries. Another process is not kept out, as in TS.
static ONE_WRITER: Mutex<()> = Mutex::new(());

/// Loads the store at `path`, changes it and saves it as one step within this process, and says whether it did. For
/// work the user did not ask for: a file that cannot be read stays as it is. `change` must not write a whitelist
/// itself: that would wait for this call for ever.
pub fn update_whitelist(
    path: &Path,
    change: impl FnOnce(WhitelistStore) -> WhitelistStore,
) -> bool {
    let _one = ONE_WRITER.lock().unwrap_or_else(PoisonError::into_inner);
    let store = load_whitelist(path);
    !store.unreadable && write_whitelist(path, &change(store)).is_ok()
}

/// Turns allow-all off in the store at `path`, when it is on, in one step as [`update_whitelist`].
pub(crate) fn turn_allow_all_off(path: &Path) -> io::Result<()> {
    let _one = ONE_WRITER.lock().unwrap_or_else(PoisonError::into_inner);
    let store = load_whitelist(path);
    if !store.posture.allow_all {
        return Ok(());
    }
    let off = PartialEgressPosture {
        allow_all: Some(false),
        allow_web_search: None,
    };
    write_whitelist(path, &set_posture(&store, &off))
}

/// Writes the store. The caller holds [`ONE_WRITER`].
fn write_whitelist(path: &Path, store: &WhitelistStore) -> io::Result<()> {
    let clean = WhitelistStore {
        entries: store
            .entries
            .iter()
            .filter_map(|e| clean_entry(e.clone()))
            .collect(),
        version: WHITELIST_SCHEMA_VERSION,
        posture: store.posture,
        unreadable: store.unreadable,
    };
    // A store that was not loaded from the file knows nothing of what an unreadable one says: no toggle comes on.
    let found_unreadable =
        !store.unreadable && matches!(read_store_file(path, read_policy), StoreFile::Unreadable);
    let clean = if found_unreadable {
        WhitelistStore {
            posture: unreadable_store().posture,
            ..clean
        }
    } else {
        clean
    };
    write_store_file(
        path,
        store_json(&clean).pretty().as_bytes(),
        store.unreadable || found_unreadable,
        "",
    )
}

/// Saves a change the user made (JSON, 2-space indent, atomic, 0600); errors are swallowed. Work nobody asked for
/// must not save a store marked `unreadable`. Over a file that cannot be read, a store that was not loaded from it is
/// written with both toggles off. To change what is there, use [`update_whitelist`].
pub fn save_whitelist(path: &Path, store: &WhitelistStore) {
    let _one = ONE_WRITER.lock().unwrap_or_else(PoisonError::into_inner);
    // Best effort: a failed write never breaks a turn.
    let _ = write_whitelist(path, store);
}
