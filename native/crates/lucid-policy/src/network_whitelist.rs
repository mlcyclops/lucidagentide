// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/network_whitelist.ts` (ADR-0106, ADR-0843): the host of a target, host lists, the user-authored
//! network whitelist and the store files.

use crate::fsread::{FileRead, read_store};
use crate::json::Value;
use crate::jsutil::{Json, js_trim, utf16_head, utf16_len};
use crate::lockdown_route::{strip_brackets, url_scheme_host};
use crate::managed_config::{ManagedEgressPolicy, PolicyList};
use crate::store_lock;
use std::borrow::Cow;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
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
    /// The user allowed this exact name at an address on the local network. On an entry handed to
    /// [`upsert_entry`], `Some(false)` takes the answer back and `None` leaves what the entry had; a stored entry
    /// holds `Some(true)` or `None`.
    pub local_address: Option<bool>,
    /// The same for this machine's own address.
    pub loopback_address: Option<bool>,
    /// The same for a name LUCID could not look up.
    pub no_lookup: Option<bool>,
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
            local_address: None,
            loopback_address: None,
            no_lookup: None,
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
    /// The patterns of entries left out on load (no id, or a scope or call budget that cannot be read), for
    /// Settings to name; a save keeps a copy of the old text. Never written to the file.
    pub dropped: Vec<String>,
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
        dropped: Vec::new(),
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

/// The IPv4 address inside any IPv6 form that carries one: those of [`ipv4_of`], translated `::ffff:0:0:0/96`, the
/// local-use prefix `64:ff9b:1::/48` (last 32 bits), 6to4 `2002::/16` and compatible `::a.b.c.d`. For the checks that
/// hold an address back (metadata, denied ranges, always-ask, this machine); allowing goes by [`ipv4_of`].
pub fn embedded_ipv4(host: &str) -> Option<Cow<'_, str>> {
    if let Some(plain) = ipv4_of(host) {
        return Some(plain);
    }
    let groups: [u32; 8] = ipv6_groups(host)?.try_into().ok()?;
    if groups.iter().any(|&g| g > 0xffff) {
        return None;
    }
    let [g0, g1, g2, g3, g4, g5, g6, g7] = groups;
    let dotted = |high: u32, low: u32| {
        Cow::Owned(format!(
            "{}.{}.{}.{}",
            high >> 8,
            high & 255,
            low >> 8,
            low & 255
        ))
    };
    if g0 == 0x2002 {
        return Some(dotted(g1, g2));
    }
    let translated = [g0, g1, g2, g3, g4, g5] == [0, 0, 0, 0, 0xffff, 0];
    let local_nat64 = g0 == 0x64 && g1 == 0xff9b && g2 == 1;
    let compatible = [g0, g1, g2, g3, g4, g5] == [0; 6] && g6 != 0;
    (translated || local_nat64 || compatible).then(|| dotted(g6, g7))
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
const METADATA_HOSTS: [&str; 13] = [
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
    "169.254.42.42",      // Scaleway
    "fd00:42::42",        // Scaleway
    "metadata",           // Google (the short name in its identity token guide)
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
        // `build01:443`, only a port after the colon
        let (name, port) = t.split_once(':')?;
        (!name.is_empty() && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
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

/// A managed host list, read whole. Blank entries are skipped; `None` when the list or any entry cannot be read.
pub(crate) fn managed_entries(list: &PolicyList) -> Option<Vec<HostEntry>> {
    match list {
        PolicyList::Unset => Some(Vec::new()),
        PolicyList::Strings(v) => v
            .iter()
            .filter(|h| !js_trim(h).is_empty())
            .map(|h| parse_host_entry(h))
            .collect(),
        PolicyList::Malformed => None,
    }
}

/// Both managed host lists, read whole.
pub(crate) struct ManagedLists {
    denied: Vec<HostEntry>,
    allowed: Vec<HostEntry>,
}

impl ManagedLists {
    /// `None` when a list or any entry cannot be read.
    pub(crate) fn read(managed: &ManagedEgressPolicy) -> Option<Self> {
        Some(Self {
            denied: managed_entries(&managed.denied_hosts)?,
            allowed: managed_entries(&managed.allowed_hosts)?,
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
    entries
        .iter()
        .find(|e| in_scope(e, proj.as_deref(), ctx) && entry_matches(e, &host))
}

/// Whether the entry, alone, grants the normalized `host` in this context.
pub(crate) fn entry_applies(e: &WhitelistEntry, host: &str, ctx: &WhitelistContext) -> bool {
    let project = ctx
        .project
        .as_deref()
        .map(norm_project)
        .filter(|p| !p.is_empty());
    in_scope(e, project.as_deref(), ctx) && entry_matches(e, host)
}

/// Whether the entry counts in this context; `project` is the normalized project of `ctx`.
fn in_scope(e: &WhitelistEntry, project: Option<&str>, ctx: &WhitelistContext) -> bool {
    match e.scope {
        TrustScope::Project => match (project, e.project.as_deref().filter(|p| !p.is_empty())) {
            (Some(p), Some(of_entry)) => norm_project(of_entry) == p,
            _ => false,
        },
        TrustScope::Loop => ctx.r#loop == Some(true),
        TrustScope::Always => true,
    }
}

fn entry_matches(e: &WhitelistEntry, host: &str) -> bool {
    if e.kind == EntryKind::Ip {
        match_ip(&e.pattern, host) && !(is_metadata_host(host) && e.pattern.contains('/'))
    } else {
        match_domain(&e.pattern, host)
    }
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
    // A call budget that cannot be read leaves the entry out: it never grants more than was written.
    if e.id.is_empty()
        || e.pattern.is_empty()
        || e.call_budget.is_some_and(|b| !(b.is_finite() && b >= 0.0))
    {
        return None;
    }
    e.call_budget = e.call_budget.map(f64::floor);
    e.local_address = e.local_address.filter(|&yes| yes);
    e.loopback_address = e.loopback_address.filter(|&yes| yes);
    e.no_lookup = e.no_lookup.filter(|&yes| yes);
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
    // A scope or call budget that cannot be read leaves the entry out: it never grants more than was written.
    let scope = match v.get("scope") {
        None => TrustScope::Always,
        Some(s) => s.as_str()?.parse().ok()?,
    };
    let call_budget = match v.get("callBudget") {
        None | Some(Value::Null) => None,
        Some(b) => Some(b.as_f64()?),
    };
    let yes = |k: &str| (v.get(k) == Some(&Value::Bool(true))).then_some(true);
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
        call_budget,
        auth,
        added_at: v.get("addedAt").and_then(Value::as_f64),
        local_address: yes("localAddress"),
        loopback_address: yes("loopbackAddress"),
        no_lookup: yes("noLookup"),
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
    let mut entries = Vec::new();
    let mut dropped = Vec::new();
    for e in raw
        .get("entries")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        match sanitize_entry(e) {
            Some(entry) => entries.push(entry),
            None => dropped.push(
                str_of(e, "pattern")
                    .filter(|p| !js_trim(p).is_empty())
                    .map_or_else(|| "(no name)".to_owned(), |p| utf16_head(&p, 200)),
            ),
        }
    }
    WhitelistStore {
        version: WHITELIST_SCHEMA_VERSION,
        entries,
        posture: sanitize_posture(raw.get("posture").unwrap_or(&Value::Null)),
        unreadable: false,
        dropped,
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
        dropped: store.dropped.clone(),
    }
}

/// The store after an entry edit; the posture, the `unreadable` mark and the names of what was left out stay.
fn edited(store: &WhitelistStore, entries: Vec<WhitelistEntry>) -> WhitelistStore {
    WhitelistStore {
        version: WHITELIST_SCHEMA_VERSION,
        entries,
        posture: store.posture,
        unreadable: store.unreadable,
        dropped: store.dropped.clone(),
    }
}

/// Copy of `store` with `entry` cleaned and appended, replacing any entry with the same id; invalid entries are
/// ignored. The user's answers about the name's address stay for the same name, unless the new entry names them.
pub fn upsert_entry(store: &WhitelistStore, entry: &WhitelistEntry) -> WhitelistStore {
    match clean_entry(entry.clone()) {
        None => edited(store, store.entries.clone()),
        Some(mut clean) => {
            let same_name = |old: &&WhitelistEntry| {
                old.id == clean.id
                    && js_trim(&old.pattern).to_lowercase() == clean.pattern.to_lowercase()
            };
            if let Some(old) = store.entries.iter().find(same_name) {
                if entry.local_address.is_none() {
                    clean.local_address = old.local_address;
                }
                if entry.loopback_address.is_none() {
                    clean.loopback_address = old.loopback_address;
                }
                if entry.no_lookup.is_none() {
                    clean.no_lookup = old.no_lookup;
                }
            }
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

/// Reads a store file: a regular file within the size limit, else it cannot be read. A link to nowhere is present.
pub(crate) fn read_store_file(path: &Path) -> StoreFile {
    match read_store(path) {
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

/// Why a save keeps the old text of the file beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Keep {
    /// The new content is all of the old, changed.
    Nothing,
    /// The store was loaded as unreadable, or the file cannot be read now.
    Unreadable,
    /// Entries were left out on load.
    Dropped,
}

/// Replaces a store file whole (atomic, user-only). Unless `keep` is [`Keep::Nothing`] the old text is first copied
/// beside it; when that copy fails, the file stays as it is. `note` ends the log line of such a write.
#[expect(
    clippy::print_stderr,
    reason = "the TS console.error: the engine's log is its stderr"
)]
pub(crate) fn write_store_file(
    path: &Path,
    bytes: &[u8],
    keep: Keep,
    note: &str,
) -> io::Result<()> {
    let target = store_target(path)?;
    let kept = (keep != Keep::Nothing)
        .then(|| keep_copy(path, &target))
        .transpose()?;
    lucid_base::atomic_file::write_atomic(&target, bytes)?;
    if let Some(kept) = kept {
        let why = if keep == Keep::Unreadable {
            "could not be read and was written new"
        } else {
            "had entries LUCID could not read and was written without them"
        };
        eprintln!("[egress] {} {why}; {kept}{note}", path.display());
    }
    Ok(())
}

/// A posture that is there but is not an object of booleans: the file it is in cannot be read.
fn posture_unreadable(posture: Option<&Value>) -> bool {
    posture.is_some_and(|p| {
        !p.is_object()
            || ["allowAll", "allowWebSearch"]
                .iter()
                .any(|k| p.get(k).is_some_and(|v| v.as_bool().is_none()))
    })
}

/// Loads the store at `path`. A missing file is the default store; an unreadable one (also one with a posture value
/// of the wrong type) has no entries, both toggles off, and is marked.
pub fn load_whitelist(path: &Path) -> WhitelistStore {
    match read_store_file(path) {
        StoreFile::Missing => empty_store(),
        StoreFile::Object(v) if !posture_unreadable(v.get("posture")) => sanitize_store(&v),
        StoreFile::Object(_) | StoreFile::Unreadable => unreadable_store(),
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
            for (key, yes) in [
                ("localAddress", e.local_address),
                ("loopbackAddress", e.loopback_address),
                ("noLookup", e.no_lookup),
            ] {
                if yes == Some(true) {
                    o.push((key, Json::Bool(true)));
                }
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

/// The entries as the engine's routes send them: the fields of the file.
#[must_use]
pub fn entries_value(store: &WhitelistStore) -> serde_json::Value {
    // Read back from the text, so a whole number stays one.
    serde_json::from_str::<serde_json::Value>(&store_json(store).pretty())
        .ok()
        .and_then(|mut v| v.get_mut("entries").map(serde_json::Value::take))
        .unwrap_or_default()
}

/// Held across every change within this process, so that its threads wait for one another without using up the wait
/// of the file lock, which keeps the other processes out.
static ONE_WRITER: Mutex<()> = Mutex::new(());

/// The right to change the network lists from this process, held while a file lock is taken.
pub(crate) fn one_writer() -> MutexGuard<'static, ()> {
    ONE_WRITER.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Loads the store at `path`, changes it and saves it under the lock of the file, and says whether it did. For work
/// the user did not ask for: a file that cannot be read whole (unreadable, or with entries left out) stays as it is.
/// `change` must not write a whitelist itself: that would wait for this call for ever.
pub fn update_whitelist(
    path: &Path,
    change: impl FnOnce(WhitelistStore) -> WhitelistStore,
) -> bool {
    let _one = one_writer();
    let save = || -> io::Result<bool> {
        let held = store_lock::lock(path)?;
        let store = load_whitelist(path);
        if store.unreadable || !store.dropped.is_empty() {
            return Ok(false);
        }
        let next = change(store);
        held.check()?;
        write_whitelist(path, &next).map(|()| true)
    };
    save().unwrap_or(false)
}

/// Loads the store at `path`, applies a change the user made and saves it under the lock of the file; returns what
/// was saved. Over a file that could not be read, or with entries left out, the old text is kept beside it. `change`
/// must not write a whitelist itself.
///
/// # Errors
/// The change was not saved: the lock could not be had or was taken over, or the write failed.
pub fn edit_whitelist(
    path: &Path,
    change: impl FnOnce(WhitelistStore) -> WhitelistStore,
) -> io::Result<WhitelistStore> {
    let _one = one_writer();
    let held = store_lock::lock(path)?;
    let next = change(load_whitelist(path));
    held.check()?;
    write_whitelist(path, &next)?;
    Ok(next)
}

/// Writes the store. The caller holds [`one_writer`] and the lock of `path`.
pub(crate) fn write_whitelist(path: &Path, store: &WhitelistStore) -> io::Result<()> {
    let clean = WhitelistStore {
        entries: store
            .entries
            .iter()
            .filter_map(|e| clean_entry(e.clone()))
            .collect(),
        version: WHITELIST_SCHEMA_VERSION,
        posture: store.posture,
        unreadable: store.unreadable,
        dropped: store.dropped.clone(),
    };
    // A store that was not loaded from the file knows nothing of what an unreadable one says: no toggle comes on.
    let found_unreadable = !store.unreadable
        && match read_store_file(path) {
            StoreFile::Unreadable => true,
            StoreFile::Object(v) => posture_unreadable(v.get("posture")),
            StoreFile::Missing => false,
        };
    let keep = if store.unreadable || found_unreadable {
        Keep::Unreadable
    } else if store.dropped.is_empty() {
        Keep::Nothing
    } else {
        Keep::Dropped
    };
    let clean = if found_unreadable {
        WhitelistStore {
            posture: unreadable_store().posture,
            ..clean
        }
    } else {
        clean
    };
    write_store_file(path, store_json(&clean).pretty().as_bytes(), keep, "")
}

/// Saves a whole store the user made (JSON, 2-space indent, atomic, 0600) under the lock of the file. Work nobody
/// asked for must not save a store marked `unreadable`. Over a file that cannot be read, a store that was not loaded
/// from it is written with both toggles off. To change what is there, use [`edit_whitelist`], which loads under the
/// same lock.
///
/// # Errors
/// The store was not saved.
pub fn save_whitelist(path: &Path, store: &WhitelistStore) -> io::Result<()> {
    edit_whitelist(path, |_| store.clone()).map(drop)
}
