// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Purchase restore planning, ported from `desktop/renderer/plugin_restore.ts`.
//!
//! What to do about purchases the engine could not put back from its backup, decided fail-closed:
//! entitled reinstalls, signed out asks to sign in, an unreachable store is offline (Retry), answered
//! but not owned is said once, and an item not sold in the store comes back only from its own file.
//! The toast copy lives here too. Pure: no I/O.

use std::collections::{HashMap, HashSet};

use super::catalog::{Entitlement, PREMIUM_PLUGINS, PremiumPlugin, Sale, is_bundle, is_entitled};

/// The stored key holding the newest engine repair already announced (an ISO time).
pub const REPAIRS_SEEN_KEY: &str = "lucid.plugins.repairs-seen.v1";
/// The stored key holding ids reported as no longer restorable automatically.
pub const RESTORE_GIVEN_UP_KEY: &str = "lucid.plugins.restore-given-up.v1";

/// A plugin's kind as the engine reports it (`PluginKind` in bridge.ts).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginKind {
    /// A web plugin.
    Web,
    /// A server plugin.
    Server,
    /// A daemon plugin.
    Daemon,
    /// A Lucid Agent World.
    World,
}

impl PluginKind {
    /// Reads the engine's kind string; anything unknown is `None`.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "web" => Some(Self::Web),
            "server" => Some(Self::Server),
            "daemon" => Some(Self::Daemon),
            "world" => Some(Self::World),
            _ => None,
        }
    }
}

/// An item's health on disk (`PluginHealthItem.status`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HealthStatus {
    /// Whole on disk.
    Ok,
    /// Gone from disk.
    Missing,
    /// On disk but damaged.
    Broken,
}

impl HealthStatus {
    /// Reads the engine's status string; anything unknown is `None`.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ok" => Some(Self::Ok),
            "missing" => Some(Self::Missing),
            "broken" => Some(Self::Broken),
            _ => None,
        }
    }
}

/// One health item, as far as the plan needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthRef {
    /// The plugin id.
    pub id: String,
    /// Its health.
    pub status: HealthStatus,
}

/// What the store said about one id.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum EntitlementAnswer {
    /// An entitlement record.
    Record(Entitlement),
    /// No record on the account.
    NoRecord,
    /// The store could not answer.
    Unreachable,
}

/// The facts a restore plan is decided from.
#[derive(Debug, Clone, Default)]
pub struct RestoreFacts {
    /// Signed in to the store.
    pub signed_in: bool,
    /// A store is set up in this build and the machine reports a network.
    pub store_reachable: bool,
    /// The store's answer per id; a missing answer reads as unreachable.
    pub entitlements: HashMap<String, EntitlementAnswer>,
    /// Now, as an ISO time.
    pub now_iso: String,
    /// Ids already reported as not restorable; automatic runs skip them.
    pub given_up: HashSet<String>,
    /// Restore purchases was pressed (asks about given-up ids again).
    pub manual: bool,
}

/// How each purchase still not whole on disk comes back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestorePlan {
    /// Entitled: reinstall from the store now.
    pub install: Vec<String>,
    /// Signed out: the account is needed first.
    pub signin: Vec<String>,
    /// The store could not be asked.
    pub offline: Vec<String>,
    /// The store answered: no active entitlement any more.
    pub not_entitled: Vec<String>,
    /// Not sold in the store: only its own package file restores it.
    pub not_in_store: Vec<String>,
}

/// The store card an id restores from: a sold, available store item that is not a pack, else `None`.
#[must_use]
pub fn restorable_store_item(id: &str) -> Option<&'static PremiumPlugin> {
    PREMIUM_PLUGINS
        .iter()
        .find(|p| p.id == id)
        .filter(|p| matches!(p.sale, Sale::Sold(t) if t.available) && !is_bundle(p))
}

/// Decides, per purchase still not whole on disk, how it comes back.
#[must_use]
pub fn plan_restore(items: &[HealthRef], f: &RestoreFacts) -> RestorePlan {
    let mut plan = RestorePlan::default();
    for it in items {
        if it.status == HealthStatus::Ok || (!f.manual && f.given_up.contains(&it.id)) {
            continue;
        }
        let id = it.id.clone();
        let bucket = if restorable_store_item(&it.id).is_none() {
            &mut plan.not_in_store
        } else if !f.store_reachable {
            &mut plan.offline
        } else if !f.signed_in {
            &mut plan.signin
        } else {
            match f.entitlements.get(&it.id) {
                None | Some(EntitlementAnswer::Unreachable) => &mut plan.offline,
                Some(EntitlementAnswer::Record(e)) if is_entitled(Some(e), &f.now_iso) => {
                    &mut plan.install
                }
                Some(_) => &mut plan.not_entitled,
            }
        };
        bucket.push(id);
    }
    plan
}

/// "Lucid Agent World(s)" when every item is a world, "plugin(s)" when none is, else "purchase(s)".
#[must_use]
pub fn purchase_noun(kinds: &[PluginKind]) -> String {
    let worlds = kinds.iter().filter(|k| **k == PluginKind::World).count();
    let base = if worlds == kinds.len() {
        "Lucid Agent World"
    } else if worlds == 0 {
        "plugin"
    } else {
        "purchase"
    };
    if kinds.len() == 1 {
        base.to_owned()
    } else {
        format!("{base}s")
    }
}

/// "A", "A and B", "A, B and C", "A, B, C and 2 more" (`max` names before "and N more").
#[must_use]
pub fn name_list<S: AsRef<str>>(names: &[S], max: usize) -> String {
    let n: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
    match n.as_slice() {
        [] => String::new(),
        [one] => (*one).to_owned(),
        _ if n.len() > max => format!("{} and {} more", n[..max].join(", "), n.len() - max),
        [head @ .., last] => format!("{} and {last}", head.join(", ")),
    }
}

/// The default `max` of [`name_list`].
pub const NAME_LIST_MAX: usize = 3;

/// A toast's title and description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreCopy {
    /// The toast title.
    pub title: String,
    /// The toast description.
    pub desc: String,
}

/// A named item of some kind, for the copy fns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedKind {
    /// The display name.
    pub name: String,
    /// The kind.
    pub kind: PluginKind,
}

fn one_or<'a>(n: usize, one: &'a str, many: &'a str) -> &'a str {
    if n == 1 { one } else { many }
}

fn names_and_noun(items: &[NamedKind]) -> (String, String) {
    let kinds: Vec<PluginKind> = items.iter().map(|i| i.kind).collect();
    let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
    (name_list(&names, NAME_LIST_MAX), purchase_noun(&kinds))
}

/// The store reinstalled these.
#[must_use]
pub fn restored_copy(items: &[NamedKind]) -> RestoreCopy {
    let n = items.len();
    let (names, noun) = names_and_noun(items);
    RestoreCopy {
        title: format!("Restored {n} {noun}"),
        desc: format!(
            "{names} {} missing or damaged and {} reinstalled from the LUCID store.",
            one_or(n, "was", "were"),
            one_or(n, "is", "are")
        ),
    }
}

/// The engine reinstalled these from their verified backups.
#[must_use]
pub fn repaired_copy(repairs: &[NamedKind]) -> RestoreCopy {
    let n = repairs.len();
    let (names, noun) = names_and_noun(repairs);
    RestoreCopy {
        title: format!("Repaired {n} {noun} after an update"),
        desc: format!(
            "{names} {} missing or damaged on disk. LUCID put {} back from the copy it kept at install, after checking the signature, checksums and security scan again.",
            one_or(n, "was", "were"),
            one_or(n, "it", "them")
        ),
    }
}

/// Whether the user is signed in, for [`pending_copy`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pending {
    /// Signed out: sign in to restore.
    SignedOut,
    /// Signed in but the store could not be reached: Retry.
    Offline,
}

/// Still not restored: signed out, or the store not reachable.
#[must_use]
pub fn pending_copy<S: AsRef<str>>(names: &[S], why: Pending) -> RestoreCopy {
    let n = names.len();
    let list = name_list(names, NAME_LIST_MAX);
    let (is, it) = (one_or(n, "is", "are"), one_or(n, "it", "them"));
    RestoreCopy {
        title: format!(
            "{n} purchased {} restoring",
            one_or(n, "item needs", "items need")
        ),
        desc: match why {
            Pending::SignedOut => format!(
                "{list} {is} missing or damaged on this machine. Sign in with the account that bought {it} and LUCID reinstalls {it} from the store."
            ),
            Pending::Offline => format!(
                "{list} {is} missing or damaged on this machine, and the LUCID store could not be reached to reinstall {it}. Check your connection, then Retry."
            ),
        },
    }
}

/// The store answered that these are not on the account any more.
#[must_use]
pub fn not_entitled_copy<S: AsRef<str>>(names: &[S]) -> RestoreCopy {
    let n = names.len();
    let list = name_list(names, NAME_LIST_MAX);
    let (is, it) = (one_or(n, "is", "are"), one_or(n, "it", "them"));
    RestoreCopy {
        title: if n == 1 {
            format!("{} is no longer on your account", names[0].as_ref())
        } else {
            format!("{n} items are no longer on your account")
        },
        desc: format!(
            "{list} {is} missing or damaged on this machine, and the account you are signed in with no longer owns {it}, so LUCID cannot reinstall {it} and will not keep trying. Sign in with the account that bought {it}, or buy {it} again from the Premium tab, then press Restore purchases on the Installed tab."
        ),
    }
}

/// Not sold in the store: the user's own file brings it back.
#[must_use]
pub fn not_in_store_copy<S: AsRef<str>>(names: &[S]) -> RestoreCopy {
    let n = names.len();
    RestoreCopy {
        title: format!("{n} {} could not be restored", one_or(n, "item", "items")),
        desc: format!(
            "{} {} missing or damaged and not sold in the LUCID store. Import {} package file again (Plugins, Import world file) to put {} back.",
            name_list(names, NAME_LIST_MAX),
            one_or(n, "is", "are"),
            one_or(n, "its", "their"),
            one_or(n, "it", "them")
        ),
    }
}

/// One reinstall the engine made from a backup (`PluginRepairView`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepairView {
    /// The plugin id.
    pub id: String,
    /// Its display name.
    pub name: String,
    /// Its kind.
    pub kind: PluginKind,
    /// The version put back.
    pub version: String,
    /// When, as an ISO time.
    pub at: String,
}

/// The repairs not announced yet: newer than the stored marker.
#[must_use]
pub fn unseen_repairs<'a>(repairs: &'a [RepairView], seen_at: Option<&str>) -> Vec<&'a RepairView> {
    repairs
        .iter()
        .filter(|r| seen_at.is_none_or(|s| s.is_empty() || r.at.as_str() > s))
        .collect()
}

/// The newest repair time, the marker to store once they are announced.
#[must_use]
pub fn newest_repair_at<'a>(
    repairs: &'a [RepairView],
    seen_at: Option<&'a str>,
) -> Option<&'a str> {
    repairs.iter().fold(seen_at, |m, r| match m {
        Some(m) if !m.is_empty() && r.at.as_str() <= m => Some(m),
        _ => Some(r.at.as_str()),
    })
}

fn is_plugin_id(s: &str) -> bool {
    let b = s.as_bytes();
    let ok = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    (1..=64).contains(&b.len()) && ok(b[0]) && b[1..].iter().all(|&c| ok(c) || c == b'-')
}

/// A stored id list (`RESTORE_GIVEN_UP_KEY`): well-formed ids in first-seen order, deduplicated;
/// anything malformed reads as empty.
#[must_use]
pub fn parse_id_list(raw: Option<&str>) -> Vec<String> {
    let Ok(serde_json::Value::Array(v)) = serde_json::from_str(raw.unwrap_or("[]")) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for s in v.iter().filter_map(serde_json::Value::as_str) {
        if is_plugin_id(s) && !out.iter().any(|x| x == s) {
            out.push(s.to_owned());
        }
    }
    out
}
