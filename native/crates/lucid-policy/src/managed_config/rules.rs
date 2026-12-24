// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The type and the strictest value of every known setting (`RULES` of `desktop/managed_config.ts`, ADR-0844).

use lucid_attach::attach_kinds::ATTACH_LIMITS;

use super::RiskTier;
use crate::json::Value;
use crate::jsutil::js_trim;

/// The members of a JSON object, in order.
pub(super) type Members = Vec<(String, Value)>;

/// Matches no program, host, relay, model or email domain (RFC 2606 reserves `.invalid`).
pub(super) const NO_MATCH: &str = "policy-unreadable.invalid";

/// The denylist entry that stands for every program.
pub(crate) const EVERY_PROGRAM: &str = "*";

type Rules = &'static [(&'static str, Rule)];

/// What a setting must be. The value in a rule is its strictest one, which a value of the wrong type becomes; a
/// setting without one restricts nothing and is dropped.
enum Rule {
    Text,
    TextOr(&'static str),
    Switch(bool),
    Count(u32),
    Strings(&'static [&'static str]),
    /// A list of programs. An entry that names none stands for every program.
    Programs,
    OneOf(&'static [&'static str], Option<&'static str>),
    Tier,
    /// The skill registry's `{ name, kind, .. }` list.
    Remotes,
    /// Any list; its entries are judged one by one where they are read.
    Catalog,
    Section(Rules),
}

use Rule::{
    Catalog, Count, OneOf, Programs, Remotes, Section, Strings, Switch, Text, TextOr, Tier,
};

const RULES: Rules = &[
    ("orgName", Text),
    (
        "attribution",
        Section(&[
            ("requireEmail", Switch(true)),
            ("allowSkip", Switch(false)),
            ("allowedEmailDomains", Strings(&[NO_MATCH])),
        ]),
    ),
    ("asksageOnly", Switch(true)),
    (
        "updateChannel",
        OneOf(&["github", "feed", "managed"], Some("managed")),
    ),
    // "feed" without a URL is "managed" (resolve_update_policy).
    ("updateFeedUrl", Text),
    (
        "security",
        Section(&[
            (
                "exec",
                Section(&[
                    ("maxAutoTier", Tier),
                    ("disableDangerMode", Switch(true)),
                    ("denylist", Programs),
                    ("requireIsolation", Switch(true)),
                    ("lock", Switch(true)),
                ]),
            ),
            (
                "egress",
                Section(&[
                    ("allowedHosts", Strings(&[NO_MATCH])),
                    ("deniedHosts", Strings(&[NO_MATCH])), // see close_lists
                    ("disableDangerMode", Switch(true)),
                    ("lock", Switch(true)),
                ]),
            ),
            (
                "loop",
                Section(&[("maxAutoTier", Tier), ("lock", Switch(true))]),
            ),
            (
                "sandbox",
                Section(&[
                    ("allowUserOff", Switch(false)),
                    ("readFolders", Strings(&[])),
                    ("readWriteFolders", Strings(&[])),
                    ("lockUserFolders", Switch(true)),
                ]),
            ),
            ("crypto", Section(&[("requireFips", Switch(true))])),
            (
                "attachments",
                Section(&[
                    ("enabled", Switch(false)),
                    ("maxFiles", Count(1)),
                    ("maxBytes", Count(1)),
                    // A short retention deletes, so the normal time is the safe value.
                    ("retentionDays", Count(ATTACH_LIMITS.retention_days)),
                ]),
            ),
        ]),
    ),
    (
        "logging",
        Section(&[
            ("enabled", Switch(true)),
            (
                "sink",
                OneOf(
                    &[
                        "file", "splunk", "syslog", "elastic", "aws", "azure", "gcp", "tenable",
                    ],
                    Some("file"),
                ),
            ),
            ("endpoint", Text),
            ("format", OneOf(&["ocsf", "cef", "json"], None)),
        ]),
    ),
    (
        "models",
        Section(&[
            ("asksageOnly", Switch(true)),
            ("allowed", Strings(&[NO_MATCH])),
            ("denied", Strings(&[NO_MATCH])), // see close_lists
            ("lock", Switch(true)),
        ]),
    ),
    (
        "skillRegistry",
        Section(&[
            ("enabled", Switch(false)),
            ("localRoot", Text),
            ("remotes", Remotes),
        ]),
    ),
    (
        "collab",
        Section(&[
            ("allowServe", Switch(false)),
            ("allowedBinds", Strings(&[])), // no binds listed: this machine only
            ("allowedRelays", Strings(&[NO_MATCH])),
            ("lock", Switch(true)),
        ]),
    ),
    ("workspaceRoots", Strings(&["/lucid-policy-unusable"])),
    ("mcpCatalog", Catalog),
    ("browserRelay", TextOr("off")), // an unknown word reads as "off" (managed_browser_relay)
    ("browserRelayExtensionDir", Text),
    (
        "jobs",
        Section(&[
            ("enabled", Switch(false)),
            ("allowExternalWake", Switch(false)),
            ("maxAutoTier", Tier),
            ("maxArmed", Count(0)),
            ("lock", Switch(true)),
        ]),
    ),
    ("fleet", Section(&[("maxLanes", Count(0))])),
    ("features", Section(&[("agentNames", Switch(false))])),
];

fn string(s: &str) -> Value {
    Value::String(s.to_owned())
}

fn list(entries: &[&str]) -> Value {
    Value::Array(entries.iter().map(|e| string(e)).collect())
}

/// A list of strings without its entries of empty text. `None` when it is not one, or when nothing else was in it:
/// only a list written as `[]` is an empty list.
fn read_strings(v: Value) -> Option<Value> {
    let Value::Array(all) = v else { return None };
    if !all.iter().all(|x| x.as_str().is_some()) {
        return None;
    }
    let written_empty = all.is_empty();
    let kept: Vec<Value> = all
        .into_iter()
        .filter(|x| x.as_str().is_some_and(|s| !js_trim(s).is_empty()))
        .collect();
    (written_empty || !kept.is_empty()).then_some(Value::Array(kept))
}

impl Rule {
    /// The setting's value, or `None` for one of the wrong type.
    fn read(&self, v: Value) -> Option<Value> {
        let right = match self {
            Text | TextOr(_) => v.as_str().is_some(),
            Switch(_) => v.as_bool().is_some(),
            Count(_) => v.as_f64().is_some_and(f64::is_finite),
            Strings(_) => return read_strings(v),
            Programs => v.as_array().is_some_and(|list| {
                list.iter()
                    .all(|x| x.as_str().is_some_and(|s| !js_trim(s).is_empty()))
            }),
            OneOf(words, _) => v.as_str().is_some_and(|s| words.contains(&s)),
            Tier => RiskTier::from_value(&v).is_some(),
            Remotes => v.as_array().is_some_and(|remotes| {
                let text = |r: &Value, key| r.get(key).is_some_and(|x| x.as_str().is_some());
                remotes.iter().all(|r| text(r, "name") && text(r, "kind"))
            }),
            Catalog => v.as_array().is_some(),
            Section(rules) => {
                let Value::Object(members) = v else {
                    return None;
                };
                return Some(Value::Object(conform_with(rules, members)));
            }
        };
        right.then_some(v)
    }

    fn strictest(&self) -> Option<Value> {
        Some(match self {
            Text => return None,
            TextOr(word) => string(word),
            Switch(on) => Value::Bool(*on),
            Count(n) => Value::Number(f64::from(*n)),
            Strings(entries) => list(entries),
            Programs => list(&[EVERY_PROGRAM]),
            OneOf(_, word) => string((*word)?),
            Tier => string(RiskTier::T0.as_str()),
            Remotes => list(&[]),
            // No usable entry: Quick connect offers nothing (managed_mcp_listed).
            Catalog => list(&[NO_MATCH]),
            Section(rules) => Value::Object(strictest_of(rules)),
        })
    }
}

fn strictest_of(rules: Rules) -> Members {
    rules
        .iter()
        .filter_map(|(key, rule)| Some(((*key).to_owned(), rule.strictest()?)))
        .collect()
}

fn conform_with(rules: Rules, members: Members) -> Members {
    members
        .into_iter()
        .filter_map(|(key, v)| {
            let Some((_, rule)) = rules.iter().find(|(name, _)| *name == key) else {
                return Some((key, v));
            };
            if v == Value::Null {
                return None;
            }
            let v = rule.read(v).or_else(|| rule.strictest())?;
            Some((key, v))
        })
        .collect()
}

/// Gives every known setting its type or its strictest value. Null means absent; a setting without a rule is kept as
/// it is.
pub(super) fn conform(members: Members) -> Members {
    conform_with(RULES, members)
}

/// What applies while a policy source is present and cannot be used: every restriction on, every list closed.
pub(super) fn strictest() -> Members {
    strictest_of(RULES)
}

/// A deny list cannot say "everything", so one that could not be read closes the allow list beside it.
pub(super) fn close_lists(policy: &mut Members) {
    if let Some(security) = section_mut(policy, "security") {
        close(security, "egress", "deniedHosts", "allowedHosts");
    }
    close(policy, "models", "denied", "allowed");
}

fn close(members: &mut Members, section: &str, deny: &str, allow: &str) {
    let Some(lists) = section_mut(members, section) else {
        return;
    };
    let unread = |v: &Value| {
        v.as_array()
            .is_some_and(|l| l.iter().any(|x| x.as_str() == Some(NO_MATCH)))
    };
    if member(lists, deny).is_some_and(unread) {
        set(lists, allow, list(&[NO_MATCH]));
    }
}

fn section_mut<'a>(members: &'a mut Members, key: &str) -> Option<&'a mut Members> {
    members.iter_mut().find_map(|(k, v)| match v {
        Value::Object(m) if k == key => Some(m),
        _ => None,
    })
}

/// `target[key] = value`: an existing key keeps its place.
pub(super) fn set(target: &mut Members, key: &str, value: Value) {
    match target.iter_mut().find(|(k, _)| k == key) {
        Some(entry) => entry.1 = value,
        None => target.push((key.to_owned(), value)),
    }
}

pub(super) fn member<'a>(m: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    m.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}
