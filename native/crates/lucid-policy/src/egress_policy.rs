// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/egress_policy.ts` (ADR-0062, ADR-0094, ADR-0106, ADR-0108): whether a URL an agent wants to
//! reach is auto-allowed or must go to the user. A malformed managed host list, or a store that cannot be read,
//! prompts.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::fsread::{FileRead, read_bounded};
use crate::json::Value;
use crate::jsutil::{Json, WS_CLASS, js_trim, os_home_dir, utf16_len};
use crate::lockdown_route::url_scheme_host;
use crate::managed_config::{ManagedEgressPolicy, PolicyList, managed_config, truthy};
use crate::network_whitelist::{
    EgressPosture, WhitelistContext, WhitelistEntry, WhitelistStore, default_whitelist_path,
    empty_store, is_ipv4, load_whitelist, match_ip, whitelist_match,
};

/// The answer the user gave the approval dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum EgressChoice {
    /// Approve this call only.
    AllowOnce,
    /// Approve and auto-allow the host from now on.
    AllowSite,
    /// Approve, and always ask for the host again.
    AskSite,
    /// Auto-allow all egress.
    Danger,
    /// Block this call.
    Deny,
}

impl EgressChoice {
    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AllowOnce => "allow-once",
            Self::AllowSite => "allow-site",
            Self::AskSite => "ask-site",
            Self::Danger => "danger",
            Self::Deny => "deny",
        }
    }
}

impl std::str::FromStr for EgressChoice {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        [
            Self::AllowOnce,
            Self::AllowSite,
            Self::AskSite,
            Self::Danger,
            Self::Deny,
        ]
        .into_iter()
        .find(|c| c.as_str() == s)
        .ok_or(())
    }
}

/// Auto-allow or ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum EgressVerdict {
    /// Goes through unasked.
    Allow,
    /// Needs the dialog (blocked when there is no one to ask).
    Prompt,
}

impl EgressVerdict {
    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Prompt => "prompt",
        }
    }
}

/// The user's standing choices (`~/.omp/lucid-egress.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain data mirrored from the TS interface"
)]
pub struct EgressStore {
    /// Allow all egress.
    pub danger_mode: bool,
    /// Hosts auto-allowed.
    pub allow_hosts: Vec<String>,
    /// Hosts that always prompt, even in danger mode.
    pub always_ask_hosts: Vec<String>,
}

/// Lowercase host of a URL (the per-site key), or a bare or scheme-less host; `None` when nothing names a host.
pub fn extract_host(url: &str) -> Option<String> {
    static BARE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!("^(?:[A-Za-z]+://)?([^/:{WS_CLASS}]+)")).expect("constant pattern")
    });
    if url.is_empty() {
        return None;
    }
    if let Some((_, host)) = url_scheme_host(url) {
        let host = host.to_lowercase();
        return (!host.is_empty()).then_some(host);
    }
    BARE.captures(js_trim(url)).map(|c| c[1].to_lowercase())
}

/// Whether a browser target is a local file (`file://` or a clearly absolute path) rather than a website.
pub fn is_local_file_target(target: &str) -> bool {
    static SCHEME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("^[A-Za-z][A-Za-z0-9+.-]*://").expect("constant pattern"));
    let t = js_trim(target);
    if t.get(..7)
        .is_some_and(|h| h.eq_ignore_ascii_case("file://"))
    {
        return true;
    }
    if SCHEME.is_match(t) {
        return false;
    }
    match t.as_bytes() {
        [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic() => true,
        [b'\\', b'\\', ..] | [b'~', b'\\' | b'/', ..] | [b'/', ..] => true,
        _ => false,
    }
}

/// The store's answer for `url`; an ask pin beats danger mode, and a URL without a host prompts.
pub fn egress_verdict(store: &EgressStore, url: &str) -> EgressVerdict {
    let Some(host) = extract_host(url) else {
        return EgressVerdict::Prompt;
    };
    if store.always_ask_hosts.contains(&host) {
        return EgressVerdict::Prompt;
    }
    if store.allow_hosts.contains(&host) || store.danger_mode {
        return EgressVerdict::Allow;
    }
    EgressVerdict::Prompt
}

/// Keeps the first of each value, in order (a JS `Set`).
fn unique(list: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    list.into_iter()
        .filter(|x| seen.insert(x.clone()))
        .collect()
}

/// A new store with the user's choice for `url` folded in.
pub fn apply_egress_choice(store: &EgressStore, url: &str, choice: EgressChoice) -> EgressStore {
    let mut next = EgressStore {
        danger_mode: store.danger_mode,
        allow_hosts: unique(store.allow_hosts.iter().cloned()),
        always_ask_hosts: unique(store.always_ask_hosts.iter().cloned()),
    };
    let add = |list: &mut Vec<String>, host: &str| {
        if !list.iter().any(|h| h == host) {
            list.push(host.to_owned());
        }
    };
    match (choice, extract_host(url)) {
        (EgressChoice::AllowSite, Some(host)) => {
            add(&mut next.allow_hosts, &host);
            next.always_ask_hosts.retain(|h| *h != host);
        }
        (EgressChoice::AskSite, Some(host)) => {
            add(&mut next.always_ask_hosts, &host);
            next.allow_hosts.retain(|h| *h != host);
        }
        (EgressChoice::Danger, _) => next.danger_mode = true,
        _ => {}
    }
    next
}

fn norm(host: &str) -> String {
    js_trim(host).to_lowercase()
}

/// The managed host lists, normalized; `None` when either is malformed.
struct Ceiling {
    denied: Vec<String>,
    allowed: Vec<String>,
}

fn ceiling(managed: &ManagedEgressPolicy) -> Option<Ceiling> {
    let list = |l: &PolicyList| match l {
        PolicyList::Unset => Some(Vec::new()),
        PolicyList::Strings(v) => Some(
            v.iter()
                .map(|h| norm(h))
                .filter(|h| !h.is_empty())
                .collect(),
        ),
        PolicyList::Malformed => None,
    };
    Some(Ceiling {
        denied: list(&managed.denied_hosts)?,
        allowed: list(&managed.allowed_hosts)?,
    })
}

/// A copy of the store tightened by the managed ceiling: denied hosts leave the allow list and are pinned to
/// always ask; a non-empty allow list intersects the user's and, like `disableDangerMode`, ends danger mode.
/// Malformed lists leave nothing auto-allowed.
pub fn clamp_egress(store: &EgressStore, managed: Option<&ManagedEgressPolicy>) -> EgressStore {
    let Some(managed) = managed else {
        return store.clone();
    };
    let ask = store.always_ask_hosts.iter().map(|h| norm(h));
    let Some(c) = ceiling(managed) else {
        return EgressStore {
            danger_mode: false,
            allow_hosts: Vec::new(),
            always_ask_hosts: unique(ask),
        };
    };
    EgressStore {
        danger_mode: !managed.disable_danger_mode && c.allowed.is_empty() && store.danger_mode,
        allow_hosts: unique(
            store
                .allow_hosts
                .iter()
                .map(|h| norm(h))
                .filter(|h| c.allowed.is_empty() || c.allowed.contains(h))
                .filter(|h| !c.denied.contains(h)),
        ),
        always_ask_hosts: unique(ask.chain(c.denied.iter().cloned())),
    }
}

/// The whitelist entry that grants `url`, honoring its scope; a managed-denied host, or one outside a managed allow
/// list, is never granted.
pub fn egress_whitelist_entry<'a>(
    store: Option<&'a WhitelistStore>,
    url: &str,
    managed: Option<&ManagedEgressPolicy>,
    ctx: &WhitelistContext,
) -> Option<&'a WhitelistEntry> {
    let entry = whitelist_match(store, url, ctx)?;
    let host = extract_host(url)?;
    if let Some(managed) = managed {
        let c = ceiling(managed)?;
        if c.denied.contains(&host) || (!c.allowed.is_empty() && !c.allowed.contains(&host)) {
            return None;
        }
    }
    Some(entry)
}

/// Whether [`egress_whitelist_entry`] grants `url`.
pub fn egress_whitelist_allows(
    store: Option<&WhitelistStore>,
    url: &str,
    managed: Option<&ManagedEgressPolicy>,
    ctx: &WhitelistContext,
) -> bool {
    egress_whitelist_entry(store, url, managed, ctx).is_some()
}

const PRIVATE_CIDRS: [&str; 6] = [
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "127.0.0.0/8",
    "169.254.0.0/16",
    "100.64.0.0/10",
];
/// Two-letter TLDs used generically, so normal developer and AI sites do not prompt.
const GENERIC_CCTLD: [&str; 12] = [
    "io", "ai", "co", "me", "tv", "cc", "ly", "gg", "fm", "to", "ws", "sh",
];

/// Whether the host is loopback, private, link local or an intranet name.
pub fn is_private_or_lan_host(host: &str) -> bool {
    if is_ipv4(host) {
        return PRIVATE_CIDRS.iter().any(|c| match_ip(c, host));
    }
    let h = host.to_lowercase();
    h == "localhost"
        || [".local", ".lan", ".internal", ".home"]
            .iter()
            .any(|s| h.ends_with(s))
        || !h.contains('.')
}

/// Whether the host ends in a foreign country-code TLD.
pub fn is_foreign_tld(host: &str) -> bool {
    if host.is_empty() || is_ipv4(host) {
        return false;
    }
    let h = host.to_lowercase();
    let tld = h.rsplit('.').next().unwrap_or_default();
    utf16_len(tld) == 2 && tld != "us" && !GENERIC_CCTLD.contains(&tld)
}

/// Under allow-all: LAN and ordinary domains pass; a public IP literal, a foreign ccTLD or no host prompts.
pub fn egress_allow_all_verdict(url: &str) -> EgressVerdict {
    let Some(host) = extract_host(url) else {
        return EgressVerdict::Prompt;
    };
    if is_private_or_lan_host(&host) {
        return EgressVerdict::Allow;
    }
    if is_ipv4(&host) || is_foreign_tld(&host) {
        return EgressVerdict::Prompt;
    }
    EgressVerdict::Allow
}

/// Whether the policy takes allow-all out of the user's hands: a disable, a non-empty `allowedHosts` (even one of
/// blanks, as the TS counts the raw list), or a list that cannot be read.
pub fn egress_allow_all_managed(managed: Option<&ManagedEgressPolicy>) -> bool {
    managed.is_some_and(|m| {
        m.disable_danger_mode
            || matches!(&m.allowed_hosts, PolicyList::Strings(hosts) if !hosts.is_empty())
            || ceiling(m).is_none()
    })
}

/// The posture with allow-all forced off under [`egress_allow_all_managed`].
pub fn clamp_posture(
    posture: EgressPosture,
    managed: Option<&ManagedEgressPolicy>,
) -> EgressPosture {
    EgressPosture {
        allow_all: posture.allow_all && !egress_allow_all_managed(managed),
        allow_web_search: posture.allow_web_search,
    }
}

/// Which layer decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum EgressVia {
    /// A curated whitelist entry.
    Whitelist,
    /// The allow-all posture.
    AllowAll,
    /// The standing per-host store.
    Host,
}

impl EgressVia {
    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Whitelist => "whitelist",
            Self::AllowAll => "allow-all",
            Self::Host => "host",
        }
    }
}

/// A verdict, the layer that gave it, and the granting entry (for its per-loop call budget).
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the TS `EgressDecision` object")]
pub struct EgressDecision {
    /// Allow or prompt.
    pub verdict: EgressVerdict,
    /// Deciding layer.
    pub via: EgressVia,
    /// Set when `via` is the whitelist.
    pub entry: Option<WhitelistEntry>,
}

/// Decides `url`: (1) a whitelist match allows; (2) else under allow-all the classifier may allow; (3) else the
/// standing store, clamped by the policy. A malformed managed list prompts.
pub fn decide_egress(
    url: &str,
    ctx: &WhitelistContext,
    managed: Option<&ManagedEgressPolicy>,
    whitelist: &WhitelistStore,
    store: &EgressStore,
) -> EgressDecision {
    let by = |verdict, via| EgressDecision {
        verdict,
        via,
        entry: None,
    };
    if managed.is_some_and(|m| ceiling(m).is_none()) {
        return by(EgressVerdict::Prompt, EgressVia::Host);
    }
    if let Some(entry) = egress_whitelist_entry(Some(whitelist), url, managed, ctx) {
        return EgressDecision {
            entry: Some(entry.clone()),
            ..by(EgressVerdict::Allow, EgressVia::Whitelist)
        };
    }
    if clamp_posture(whitelist.posture, managed).allow_all
        && egress_allow_all_verdict(url) == EgressVerdict::Allow
    {
        return by(EgressVerdict::Allow, EgressVia::AllowAll);
    }
    let verdict = egress_verdict(&clamp_egress(store, managed), url);
    by(verdict, EgressVia::Host)
}

/// `~/.omp/lucid-egress.json`.
pub fn default_egress_path() -> Option<PathBuf> {
    Some(os_home_dir()?.join(".omp").join("lucid-egress.json"))
}

/// Reads the store. A missing, unreadable or mistyped file is the empty store, so everything prompts.
pub fn load_egress(path: &Path) -> EgressStore {
    let FileRead::Text { text, .. } = read_bounded(path) else {
        return EgressStore::default();
    };
    Value::parse(&text)
        .ok()
        .and_then(|v| store_from(&v))
        .unwrap_or_default()
}

fn store_from(v: &Value) -> Option<EgressStore> {
    if !v.is_object() {
        return None;
    }
    let list = |key: &str| match PolicyList::from_value(v.get(key)) {
        PolicyList::Unset => Some(Vec::new()),
        PolicyList::Strings(hosts) => Some(hosts),
        PolicyList::Malformed => None,
    };
    Some(EgressStore {
        danger_mode: truthy(v.get("dangerMode")),
        allow_hosts: list("allowHosts")?,
        always_ask_hosts: list("alwaysAskHosts")?,
    })
}

/// Writes the store by temp file and rename. Best effort: a failed write never breaks a turn.
pub fn save_egress(path: &Path, store: &EgressStore) {
    let list = |v: &[String]| Json::Arr(v.iter().map(|x| Json::Str(x.clone())).collect());
    let json = Json::Obj(vec![
        ("dangerMode", Json::Bool(store.danger_mode)),
        ("allowHosts", list(&store.allow_hosts)),
        ("alwaysAskHosts", list(&store.always_ask_hosts)),
    ]);
    let _ = lucid_base::atomic_file::write_atomic(path, json.pretty().as_bytes());
}

fn live_managed() -> Option<ManagedEgressPolicy> {
    managed_config().config.as_ref()?.egress_policy()
}

fn live_whitelist() -> WhitelistStore {
    default_whitelist_path().map_or_else(empty_store, |p| load_whitelist(&p))
}

/// The user's posture clamped by the live policy (`egressPosture`).
pub fn egress_posture() -> EgressPosture {
    clamp_posture(live_whitelist().posture, live_managed().as_ref())
}

/// [`decide_egress`] over the live policy and the user's files (`egressDecisionDetailed`).
pub fn egress_decision_detailed(url: &str, ctx: &WhitelistContext) -> EgressDecision {
    let store = default_egress_path().map_or_else(EgressStore::default, |p| load_egress(&p));
    decide_egress(url, ctx, live_managed().as_ref(), &live_whitelist(), &store)
}

/// The verdict of [`egress_decision_detailed`] (`egressDecision`).
pub fn egress_decision(url: &str, ctx: &WhitelistContext) -> EgressVerdict {
    egress_decision_detailed(url, ctx).verdict
}

/// Persists the user's choice (`recordEgress`).
pub fn record_egress(url: &str, choice: EgressChoice) {
    if let Some(path) = default_egress_path() {
        save_egress(
            &path,
            &apply_egress_choice(&load_egress(&path), url, choice),
        );
    }
}
