// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/egress_policy.ts` (ADR-0062, ADR-0094, ADR-0106, ADR-0108, ADR-0843, ADR-0857): whether a URL an agent
//! wants to reach is auto-allowed or must go to the user. A target without a host, and a store file or managed list
//! that cannot be read, prompt.

use std::borrow::Cow;
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;

use crate::json::Value;
use crate::jsutil::{Json, js_trim, os_home_dir, stringify, utf16_head, utf16_len};
use crate::managed_config::{ManagedEgressPolicy, PolicyList, managed_policy_now};
pub use crate::network_whitelist::normalize_host as extract_host;
use crate::network_whitelist::{
    EgressPosture, EntryKind, HostEntry, Keep, ManagedLists, NetZone, PartialEgressPosture,
    StoreFile, TrustScope, WhitelistContext, WhitelistEntry, WhitelistStore,
    default_whitelist_path, entry_allows, entry_covers, ipv4_of, ipv6_groups, is_metadata_host,
    load_whitelist, managed_host_problem, managed_lists_unreadable, match_ip, one_writer,
    parse_host_entry, read_store_file, remove_entry, set_posture, unreadable_store, upsert_entry,
    whitelist_match, write_store_file, write_whitelist,
};
use crate::store_lock;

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
    /// Hosts that always prompt, subdomains included, even in danger mode.
    pub always_ask_hosts: Vec<String>,
    /// The file or the managed lists could not be read: every host prompts (never written to the file).
    pub unreadable: bool,
    /// Always-ask entries that cannot be read; they make the file unreadable (never written to the file).
    pub bad_pins: Vec<String>,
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

/// One of the user's own lists, parsed.
pub(crate) fn user_list(list: &[String]) -> impl Iterator<Item = HostEntry> + '_ {
    list.iter().filter_map(|raw| parse_host_entry(raw))
}

pub(crate) fn always_asks(store: &EgressStore, host: &str) -> bool {
    user_list(&store.always_ask_hosts).any(|e| entry_covers(&e, host, true))
}

/// The store's answer for `url`; an ask pin beats danger mode, and a URL without a host prompts.
pub fn egress_verdict(store: &EgressStore, url: &str) -> EgressVerdict {
    let Some(host) = extract_host(url) else {
        return EgressVerdict::Prompt;
    };
    if store.unreadable || always_asks(store, &host) {
        return EgressVerdict::Prompt;
    }
    if user_list(&store.allow_hosts).any(|e| entry_allows(&e, &host))
        || (store.danger_mode && !is_metadata_host(&host))
    {
        return EgressVerdict::Allow;
    }
    EgressVerdict::Prompt
}

/// Keeps the first of each value, in order (a JS `Set`).
fn unique<'a>(list: impl IntoIterator<Item = &'a String>) -> Vec<String> {
    let mut seen = HashSet::new();
    list.into_iter()
        .filter(|x| seen.insert(x.as_str()))
        .cloned()
        .collect()
}

/// In full auto every site is open but those the organization's policy closes (`fullAutoEgress`): a denied host, one
/// outside its list, or all when it forbids "allow everything". The user's own pins do not count. `url` is `None` for a
/// call that names no site (a search, a file on this machine).
pub fn full_auto_egress(url: Option<&str>, managed: Option<&ManagedEgressPolicy>) -> bool {
    let open = EgressStore {
        danger_mode: true,
        ..EgressStore::default()
    };
    let store = clamp_egress(&open, managed);
    url.map_or(store.danger_mode, |url| {
        egress_verdict(&store, url) == EgressVerdict::Allow
    })
}

/// A new store with the user's choice for `url` folded in.
pub fn apply_egress_choice(store: &EgressStore, url: &str, choice: EgressChoice) -> EgressStore {
    let mut next = EgressStore {
        danger_mode: store.danger_mode,
        allow_hosts: unique(&store.allow_hosts),
        always_ask_hosts: unique(&store.always_ask_hosts),
        unreadable: store.unreadable,
        bad_pins: Vec::new(),
    };
    let add = |list: &mut Vec<String>, host: &str| {
        if !list.iter().any(|h| h == host) {
            list.push(host.to_owned());
        }
    };
    // Drop every spelling of this host from the other list ("Example.com:443" is example.com).
    let drop = |list: &mut Vec<String>, host: &str| {
        list.retain(|raw| !parse_host_entry(raw).is_some_and(|e| !e.sub && e.host == host));
    };
    match (choice, extract_host(url)) {
        (EgressChoice::AllowSite, Some(host)) => {
            add(&mut next.allow_hosts, &host);
            drop(&mut next.always_ask_hosts, &host);
        }
        (EgressChoice::AskSite, Some(host)) => {
            add(&mut next.always_ask_hosts, &host);
            drop(&mut next.allow_hosts, &host);
        }
        (EgressChoice::Danger, _) => next.danger_mode = true,
        _ => {}
    }
    next
}

/// The entries of a managed list that are not blank.
fn listed(list: &PolicyList) -> impl Iterator<Item = &String> {
    let entries: &[String] = match list {
        PolicyList::Strings(v) => v,
        _ => &[],
    };
    entries.iter().filter(|h| !js_trim(h).is_empty())
}

/// A copy of the store tightened by the managed ceiling: a host the managed lists stop leaves the allow list, denied
/// entries are pinned to always ask, and a non-empty allow list, like `disableDangerMode`, ends danger mode. A
/// managed list that cannot be read makes every host prompt.
pub fn clamp_egress(store: &EgressStore, managed: Option<&ManagedEgressPolicy>) -> EgressStore {
    let Some(managed) = managed else {
        return store.clone();
    };
    match ManagedLists::read(managed) {
        Some(lists) => clamp_with(store, managed, &lists),
        None => unreadable_egress(),
    }
}

/// [`clamp_egress`] with the policy's host lists already read.
fn clamp_with(
    store: &EgressStore,
    managed: &ManagedEgressPolicy,
    lists: &ManagedLists,
) -> EgressStore {
    let allow_hosts = store
        .allow_hosts
        .iter()
        .filter(|raw| {
            parse_host_entry(raw).is_some_and(|e| {
                let target = e
                    .cidr
                    .as_deref()
                    .map_or(e.host.as_str(), |c| c.split('/').next().unwrap_or(c));
                lists.problem(target).is_none()
            })
        })
        .cloned()
        .collect();
    EgressStore {
        danger_mode: store.danger_mode
            && !managed.disable_danger_mode
            && listed(&managed.allowed_hosts).next().is_none(),
        allow_hosts,
        always_ask_hosts: unique(
            store
                .always_ask_hosts
                .iter()
                .chain(listed(&managed.denied_hosts)),
        ),
        unreadable: store.unreadable,
        bad_pins: store.bad_pins.clone(),
    }
}

/// The whitelist entry that grants `url`, honoring its scope; a host the managed lists stop is never granted.
pub fn egress_whitelist_entry<'a>(
    store: Option<&'a WhitelistStore>,
    url: &str,
    managed: Option<&ManagedEgressPolicy>,
    ctx: &WhitelistContext,
) -> Option<&'a WhitelistEntry> {
    if managed_host_problem(managed, url).is_some() {
        return None;
    }
    whitelist_match(store, url, ctx)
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

/// Whether the (normalized) host is loopback, private, link local or an intranet name.
pub fn is_private_or_lan_host(host: &str) -> bool {
    if ipv4_of(host).is_some() {
        return PRIVATE_CIDRS.iter().any(|c| match_ip(c, host));
    }
    let h = host.to_lowercase();
    if let Some(groups) = ipv6_groups(&h) {
        // ::1, fc00::/7 and fe80::/10.
        return h == "::1"
            || groups
                .first()
                .is_some_and(|g| g & 0xfe00 == 0xfc00 || g & 0xffc0 == 0xfe80);
    }
    h == "localhost"
        || [".localhost", ".local", ".lan", ".internal", ".home"]
            .iter()
            .any(|s| h.ends_with(s))
        // A bare single-label name is an intranet name.
        || !h.contains('.')
}

pub(crate) fn is_ip_literal(host: &str) -> bool {
    host.contains(':') || ipv4_of(host).is_some()
}

/// Whether the host ends in a foreign country-code TLD or an internationalized one.
pub fn is_foreign_tld(host: &str) -> bool {
    if host.is_empty() || is_ip_literal(host) {
        return false;
    }
    let h = host.to_lowercase();
    let tld = h.rsplit('.').next().unwrap_or_default();
    tld.starts_with("xn--") || (utf16_len(tld) == 2 && tld != "us" && !GENERIC_CCTLD.contains(&tld))
}

/// Under allow-all: LAN and ordinary domains pass; a cloud metadata host, a public IP literal, a foreign TLD or no
/// host prompts.
pub fn egress_allow_all_verdict(url: &str) -> EgressVerdict {
    let Some(host) = extract_host(url) else {
        return EgressVerdict::Prompt;
    };
    if is_metadata_host(&host) {
        return EgressVerdict::Prompt;
    }
    if is_private_or_lan_host(&host) {
        return EgressVerdict::Allow;
    }
    if is_ip_literal(&host) || is_foreign_tld(&host) {
        return EgressVerdict::Prompt;
    }
    EgressVerdict::Allow
}

/// Whether the policy takes allow-all out of the user's hands: a disable, a non-empty `allowedHosts` (even one of
/// blanks), or a list that cannot be read.
pub fn egress_allow_all_managed(managed: Option<&ManagedEgressPolicy>) -> bool {
    managed.is_some_and(|m| forbids_allow_all(m) || managed_lists_unreadable(Some(m)))
}

/// The part of [`egress_allow_all_managed`] that does not read the lists.
fn forbids_allow_all(m: &ManagedEgressPolicy) -> bool {
    m.disable_danger_mode
        || matches!(&m.allowed_hosts, PolicyList::Strings(hosts) if !hosts.is_empty())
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

/// What "allow this site" keeps on the user's entry for a name that asked about its address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum RememberKind {
    /// An address on the local network.
    Local,
    /// This machine's own address.
    Loopback,
    /// A name LUCID could not look up.
    NoLookup,
}

impl RememberKind {
    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Loopback => "loopback",
            Self::NoLookup => "noLookup",
        }
    }

    /// The answer of `entry` this kind stands for.
    pub(crate) fn of(self, entry: &WhitelistEntry) -> Option<bool> {
        match self {
            Self::Local => entry.local_address,
            Self::Loopback => entry.loopback_address,
            Self::NoLookup => entry.no_lookup,
        }
    }

    fn keep_on(self, entry: &mut WhitelistEntry) {
        let answer = match self {
            Self::Local => &mut entry.local_address,
            Self::Loopback => &mut entry.loopback_address,
            Self::NoLookup => &mut entry.no_lookup,
        };
        *answer = Some(true);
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
    /// The sentence for the user when the name is allowed but an address it stands for asks.
    pub question: Option<String>,
    /// What "allow this site" keeps for that sentence.
    pub remember: Option<RememberKind>,
    /// The reason a request is refused without a question.
    pub refused: Option<String>,
}

impl EgressDecision {
    pub(crate) fn new(verdict: EgressVerdict, via: EgressVia) -> Self {
        Self {
            verdict,
            via,
            entry: None,
            question: None,
            remember: None,
            refused: None,
        }
    }
}

/// Decides `url` (`egressDecide`): (0) a target without a host, a store or managed list that cannot be read, or a
/// host the managed lists stop: prompt; (1) a whitelist match allows; (2) else under allow-all a host on the
/// always-ask list prompts and the classifier may allow; (3) else the standing store, clamped by the policy.
pub fn decide_egress(
    url: &str,
    ctx: &WhitelistContext,
    managed: Option<&ManagedEgressPolicy>,
    whitelist: &WhitelistStore,
    store: &EgressStore,
) -> EgressDecision {
    let by = EgressDecision::new;
    let prompt = by(EgressVerdict::Prompt, EgressVia::Host);
    let Some(host) = extract_host(url) else {
        return prompt;
    };
    // The managed lists are read once for the whole decision.
    let (egress, allow_all_forbidden) = match managed {
        None => (Cow::Borrowed(store), false),
        Some(m) => {
            let Some(lists) = ManagedLists::read(m) else {
                return prompt;
            };
            if lists.problem(&host).is_some() || lists.problem(url).is_some() {
                return prompt;
            }
            (
                Cow::Owned(clamp_with(store, m, &lists)),
                forbids_allow_all(m),
            )
        }
    };
    if egress.unreadable || whitelist.unreadable {
        return prompt;
    }
    if let Some(entry) = whitelist_match(Some(whitelist), url, ctx) {
        return EgressDecision {
            entry: Some(entry.clone()),
            ..by(EgressVerdict::Allow, EgressVia::Whitelist)
        };
    }
    if whitelist.posture.allow_all && !allow_all_forbidden {
        if always_asks(&egress, &host) {
            return prompt;
        }
        if egress_allow_all_verdict(url) == EgressVerdict::Allow {
            return by(EgressVerdict::Allow, EgressVia::AllowAll);
        }
    }
    by(egress_verdict(&egress, url), EgressVia::Host)
}

/// `~/.omp/lucid-egress.json`; `None` with no home folder, where the live functions read the store as unreadable.
pub fn default_egress_path() -> Option<PathBuf> {
    Some(os_home_dir()?.join(".omp").join("lucid-egress.json"))
}

/// Reads the store. A missing file is the empty store; a file that cannot be read, whose lists are not lists of
/// strings, or with an always-ask entry that cannot be read, is marked, so every host prompts.
pub fn load_egress(path: &Path) -> EgressStore {
    match read_store_file(path) {
        StoreFile::Missing => EgressStore::default(),
        StoreFile::Unreadable => unreadable_egress(),
        StoreFile::Object(v) => store_from(&v),
    }
}

fn unreadable_egress() -> EgressStore {
    EgressStore {
        unreadable: true,
        ..EgressStore::default()
    }
}

fn store_from(v: &Value) -> EgressStore {
    let list = |key: &str| match PolicyList::from_value(v.get(key)) {
        PolicyList::Unset => Some(Vec::new()),
        PolicyList::Strings(hosts) => Some(hosts),
        PolicyList::Malformed => None,
    };
    // An always-ask entry that cannot be read would ask for nothing: the file counts as unreadable, and Settings
    // names it.
    let pins = v.get("alwaysAskHosts");
    let bad_pins: Vec<String> = pins
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|e| e.as_str().and_then(parse_host_entry).is_none())
        .map(|e| utf16_head(&e.as_str().map_or_else(|| stringify(e), str::to_owned), 200))
        .collect();
    let allow_hosts = list("allowHosts");
    let always_ask_hosts = list("alwaysAskHosts");
    let arrays = pins != Some(&Value::Null)
        && !matches!(
            PolicyList::from_value(v.get("allowHosts")),
            PolicyList::Malformed
        );
    match (allow_hosts, always_ask_hosts) {
        (Some(allow_hosts), Some(always_ask_hosts)) if arrays && bad_pins.is_empty() => {
            EgressStore {
                danger_mode: v.get("dangerMode") == Some(&Value::Bool(true)),
                allow_hosts,
                always_ask_hosts,
                unreadable: false,
                bad_pins: Vec::new(),
            }
        }
        _ => EgressStore {
            bad_pins: if arrays { bad_pins } else { Vec::new() },
            ..unreadable_egress()
        },
    }
}

/// Replaces the store file whole, keeping a copy of one that could not be read.
fn try_save_egress(path: &Path, store: &EgressStore, note: &str) -> io::Result<()> {
    let list = |v: &[String]| Json::Arr(v.iter().map(|x| Json::Str(x.clone())).collect());
    let json = Json::Obj(vec![
        ("dangerMode", Json::Bool(store.danger_mode)),
        ("allowHosts", list(&store.allow_hosts)),
        ("alwaysAskHosts", list(&store.always_ask_hosts)),
    ]);
    let keep = if store.unreadable || load_egress(path).unreadable {
        Keep::Unreadable
    } else {
        Keep::Nothing
    };
    write_store_file(path, json.pretty().as_bytes(), keep, note)
}

fn live_managed() -> Option<ManagedEgressPolicy> {
    managed_policy_now().policy.config()?.egress_policy()
}

/// The whitelist at the default path. No path (no home folder) is a store that cannot be read.
fn whitelist_at(path: Option<&Path>) -> WhitelistStore {
    path.map_or_else(unreadable_store, load_whitelist)
}

/// The egress store at the default path. No path (no home folder) is a store that cannot be read.
fn egress_at(path: Option<&Path>) -> EgressStore {
    path.map_or_else(unreadable_egress, load_egress)
}

fn live_whitelist() -> WhitelistStore {
    whitelist_at(default_whitelist_path().as_deref())
}

/// The user's posture clamped by the live policy (`egressPosture`).
pub fn egress_posture() -> EgressPosture {
    clamp_posture(live_whitelist().posture, live_managed().as_ref())
}

/// [`decide_egress`] over the live policy and the user's files (`egressDecisionDetailed`).
pub fn egress_decision_detailed(url: &str, ctx: &WhitelistContext) -> EgressDecision {
    let store = egress_at(default_egress_path().as_deref());
    decide_egress(url, ctx, live_managed().as_ref(), &live_whitelist(), &store)
}

/// The verdict of [`egress_decision_detailed`] (`egressDecision`).
pub fn egress_decision(url: &str, ctx: &WhitelistContext) -> EgressVerdict {
    egress_decision_detailed(url, ctx).verdict
}

/// The store files that are present but could not be read. While there is one, every host asks.
pub fn unreadable_network_files() -> Vec<PathBuf> {
    let whitelist = default_whitelist_path().filter(|p| load_whitelist(p).unreadable);
    let egress = default_egress_path().filter(|p| load_egress(p).unreadable);
    whitelist.into_iter().chain(egress).collect()
}

/// The list entries LUCID cannot read, in words for Settings: always-ask entries (every site asks until the file is
/// saved again) and whitelist entries that are left out (`networkListProblems`).
pub fn network_list_problems() -> Vec<String> {
    let pins = egress_at(default_egress_path().as_deref()).bad_pins;
    let dropped = live_whitelist().dropped;
    pins.iter()
        .map(|p| format!("The always-ask entry \"{p}\" cannot be read."))
        .chain(
            dropped
                .iter()
                .map(|p| format!("The whitelist entry \"{p}\" cannot be read, so it is not used.")),
        )
        .collect()
}

/// Persists the user's choice (`recordEgress`). See [`record_egress_at`].
///
/// # Errors
/// The choice was not saved; the request it was about is then denied.
pub fn record_egress(
    url: &str,
    choice: EgressChoice,
    remember: Option<RememberKind>,
) -> io::Result<()> {
    match (default_egress_path(), default_whitelist_path()) {
        (Some(egress), Some(whitelist)) => {
            record_egress_at(&egress, &whitelist, url, choice, remember)
        }
        _ => Err(io::Error::new(io::ErrorKind::NotFound, "no home folder")),
    }
}

/// [`record_egress`] on the given files. `remember` is what "allow this site" keeps for a name that asked about its
/// address ([`EgressDecision::remember`]); "always ask" takes every such answer back. When the egress file cannot be
/// read its always-ask pins are not known: allow-all is turned off first and "danger" is saved for this one site.
/// The policy lock and both files are locked before anything is written, so a choice is saved whole or not at all.
///
/// # Errors
/// The choice was not saved: a lock could not be had or was taken over, or a write failed.
///
/// The egress file has no other public writer: a choice is folded into the store as it is loaded here.
///
/// ```compile_fail
/// use lucid_policy::egress_policy::save_egress;
/// ```
pub fn record_egress_at(
    egress: &Path,
    whitelist: &Path,
    url: &str,
    choice: EgressChoice,
    remember: Option<RememberKind>,
) -> io::Result<()> {
    if matches!(choice, EgressChoice::AllowOnce | EgressChoice::Deny) {
        return Ok(());
    }
    let _one = one_writer();
    let _policy = store_lock::policy_write(egress)?;
    let egress_lock = store_lock::lock(egress)?;
    let whitelist_lock = store_lock::lock(whitelist)?;
    let store = load_egress(egress);
    let loaded = load_whitelist(whitelist);
    let mut next = None;
    // Allow-all must be off before the unreadable file is replaced.
    if store.unreadable && loaded.posture.allow_all {
        let off = PartialEgressPosture {
            allow_all: Some(false),
            allow_web_search: None,
        };
        next = Some(set_posture(&loaded, &off));
    }
    match (choice, remember) {
        (EgressChoice::AllowSite, Some(kind)) => {
            next = Some(remember_in(next.as_ref().unwrap_or(&loaded), url, kind));
        }
        (EgressChoice::AskSite, _) => {
            next = forget_in(next.as_ref().unwrap_or(&loaded), url).or(next);
        }
        _ => {}
    }
    let saved = if store.unreadable && choice == EgressChoice::Danger {
        EgressChoice::AllowSite
    } else {
        choice
    };
    egress_lock.check()?;
    whitelist_lock.check()?;
    if let Some(next) = next {
        write_whitelist(whitelist, &next)?;
    }
    try_save_egress(
        egress,
        &apply_egress_choice(&store, url, saved),
        "; every other site asks until Allow all websites is turned on again in Settings",
    )
}

/// The user's entry for a name, whatever its spelling.
fn names(e: &WhitelistEntry, host: &str) -> bool {
    e.kind == EntryKind::Domain && extract_host(&e.pattern).as_deref() == Some(host)
}

/// "Allow this site" for a name that asked about its address, kept on the user's exact entry for the name or on a new
/// one.
fn remember_in(store: &WhitelistStore, url: &str, kind: RememberKind) -> WhitelistStore {
    let Some(host) = extract_host(url) else {
        return store.clone();
    };
    let mut entry = store
        .entries
        .iter()
        .find(|e| e.scope == TrustScope::Always && names(e, &host))
        .cloned()
        .unwrap_or_else(|| {
            let mut new = WhitelistEntry::new(
                &format!("local_{host}"),
                EntryKind::Domain,
                &host,
                NetZone::Internal,
                TrustScope::Always,
            );
            new.added_at = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .map(|d| (d.as_secs_f64() * 1000.0).floor());
            new
        });
    kind.keep_on(&mut entry);
    upsert_entry(store, &entry)
}

/// "Always ask" for a name takes back what "allow this site" kept for it; `None` when there is nothing to take back.
fn forget_in(store: &WhitelistStore, url: &str) -> Option<WhitelistStore> {
    let host = extract_host(url)?;
    let kept = |e: &WhitelistEntry| {
        [e.local_address, e.loopback_address, e.no_lookup].contains(&Some(true))
    };
    if !store.entries.iter().any(|e| names(e, &host) && kept(e)) {
        return None;
    }
    let mut next = remove_entry(store, &format!("local_{host}"));
    for e in next.entries.iter_mut().filter(|e| names(e, &host)) {
        e.local_address = None;
        e.loopback_address = None;
        e.no_lookup = None;
    }
    Some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_no_default_path_both_stores_are_unreadable_and_every_host_asks() {
        let (whitelist, egress) = (whitelist_at(None), egress_at(None));
        assert!(whitelist.unreadable && egress.unreadable);
        assert!(!whitelist.posture.allow_all && !whitelist.posture.allow_web_search);
        let ctx = WhitelistContext::default();
        for url in ["https://example.com/", "http://localhost:3000/"] {
            let verdict = decide_egress(url, &ctx, None, &whitelist, &egress).verdict;
            assert_eq!(verdict, EgressVerdict::Prompt, "{url}");
        }
    }

    #[test]
    fn a_choice_over_an_unreadable_file_is_saved_for_one_site_with_allow_all_off() {
        let dir = std::env::temp_dir().join(format!("lucid-record-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let (egress, whitelist) = (dir.join("egress.json"), dir.join("netwl.json"));
        let before = r#"{"alwaysAskHosts":["example.org""#;
        std::fs::write(&egress, before).expect("write");

        let record = |choice| {
            record_egress_at(&egress, &whitelist, "https://example.com/", choice, None)
                .expect("saved");
        };
        for choice in [EgressChoice::AllowOnce, EgressChoice::Deny] {
            record(choice);
        }
        assert_eq!(std::fs::read_to_string(&egress).expect("kept"), before);
        assert!(!whitelist.exists());

        record(EgressChoice::Danger);
        let saved = load_egress(&egress);
        assert!(!saved.danger_mode && !saved.unreadable);
        assert_eq!(saved.allow_hosts, ["example.com"]);
        assert!(!load_whitelist(&whitelist).posture.allow_all);
        let copies: Vec<String> = std::fs::read_dir(&dir)
            .expect("list")
            .filter_map(|e| {
                let path = e.expect("entry").path();
                (path.extension()? == "bad").then(|| std::fs::read_to_string(&path).expect("copy"))
            })
            .collect();
        assert_eq!(copies, [before]);

        // A readable file takes "danger" as chosen.
        record(EgressChoice::Danger);
        assert!(load_egress(&egress).danger_mode);
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }
}
