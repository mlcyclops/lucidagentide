// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The proxy's decision against the TypeScript of this branch (`harness/runs/egress_proxy.ts` over
//! `desktop/egress_policy.ts`), case by case from `fixtures/egress_branch.json` (regenerate with
//! `bun native/crates/lucid-policy/diff/gen_egress_branch.ts`). The store files of a case are read by both sides from
//! the same bytes. A target the TypeScript refuses is never allowed here; where the two differ, this side refuses,
//! and `PORTING.md` lists the rules (one case of each is in [`STRICTER`] and [`AS_WRITTEN`]).

use std::fs;
use std::path::{Path, PathBuf};

use lucid_policy::egress_policy::{EgressStore, load_egress};
use lucid_policy::egress_proxy::{
    Action, Channel, Decide, ProxyDecision, ProxyEvent, block_audit, decide_for_child, dns,
    host_from_absolute_uri, judge_target, target_host,
};
use lucid_policy::managed_config::{
    GroupPolicy, ManagedConfig, ManagedEgressPolicy, PolicyList, PolicySources, load_policy,
};
use lucid_policy::network_whitelist::{WhitelistContext, WhitelistStore, load_whitelist};
use lucid_policy::resolved::{Lists, decide_resolved};
use serde_json::Value;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/egress_branch.json")).expect("fixture parses")
}

fn texts(v: &Value) -> Vec<&str> {
    let list = v.as_array().expect("a list");
    list.iter().map(|t| t.as_str().expect("text")).collect()
}

fn bytes(hex: &Value) -> Vec<u8> {
    let hex = hex.as_str().expect("hex");
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("a byte"))
        .collect()
}

fn policy_list(v: &Value) -> PolicyList {
    v.as_array().map_or(PolicyList::Unset, |_| {
        PolicyList::Strings(texts(v).into_iter().map(str::to_owned).collect())
    })
}

fn managed(v: &Value) -> Option<ManagedEgressPolicy> {
    (!v.is_null()).then(|| ManagedEgressPolicy {
        allowed_hosts: policy_list(&v["allowedHosts"]),
        denied_hosts: policy_list(&v["deniedHosts"]),
        disable_danger_mode: v["disableDangerMode"] == true,
        lock: false,
    })
}

/// Writes a file body of the fixture; one that starts with `hex:` is those bytes.
fn write_body(at: &Path, text: &str) {
    match text.strip_prefix("hex:") {
        Some(hex) => fs::write(at, bytes(&Value::from(hex))),
        None => fs::write(at, text),
    }
    .expect("written");
}

/// The two store files of a case, written and read as the user's own.
fn stores(dir: &Path, pair: &Value) -> (EgressStore, WhitelistStore) {
    let (egress_at, whitelist_at) = (
        dir.join("lucid-egress.json"),
        dir.join("lucid-whitelist.json"),
    );
    for (at, body) in [
        (&egress_at, &pair["egress"]),
        (&whitelist_at, &pair["whitelist"]),
    ] {
        let _ = fs::remove_file(at);
        if let Some(text) = body.as_str() {
            write_body(at, text);
        }
    }
    (load_egress(&egress_at), load_whitelist(&whitelist_at))
}

/// Which rules decide.
#[derive(Clone, Copy)]
enum Rules {
    /// The ones the proxy asks.
    Proxy,
    /// The rules of this crate alone, without the gate of the session's tools.
    CrateAlone,
}

fn rules_with(
    egress: &EgressStore,
    whitelist: &WhitelistStore,
    managed: Option<&ManagedEgressPolicy>,
    which: Rules,
) -> Decide {
    let (egress, whitelist, managed) = (egress.clone(), whitelist.clone(), managed.cloned());
    std::sync::Arc::new(move |host, addresses| {
        let lists = Lists {
            ctx: &WhitelistContext::default(),
            managed: managed.as_ref(),
            whitelist: &whitelist,
            egress: &egress,
        };
        if matches!(which, Rules::Proxy) {
            return decide_for_child(host, lists, addresses);
        }
        let url = if host.contains(':') {
            format!("https://[{host}]/")
        } else {
            format!("https://{host}/")
        };
        decide_resolved(&url, lists, addresses)
    })
}

/// The rules the proxy asks, over the lists of a case.
fn rules(
    egress: &EgressStore,
    whitelist: &WhitelistStore,
    managed: Option<&ManagedEgressPolicy>,
) -> Decide {
    rules_with(egress, whitelist, managed, Rules::Proxy)
}

fn outcome(d: &ProxyDecision) -> String {
    let action = if d.action == Action::Allow {
        "allow"
    } else {
        "deny"
    };
    format!("{action}|{}|{}", d.reason, d.via_str())
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lucid-{name}-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("scratch folder");
    dir
}

/// The decisions of a run, compared one by one.
#[derive(Default)]
struct Tally {
    compared: usize,
    /// The same action, reason and layer.
    same: usize,
    /// Refused here and allowed by the TypeScript.
    stricter: usize,
    /// Allowed here and refused by the TypeScript. Any one fails the test.
    looser: Vec<String>,
    /// Both refuse, with reasons that should not differ.
    wrong: Vec<String>,
}

impl Tally {
    /// Decides every target with `decide` and compares with the row of the fixture; `files` names the case.
    fn add_row(&mut self, all: &Value, row: &Value, decide: &Decide, files: &str) {
        let (targets, outcomes) = (texts(&all["targets"]), texts(&all["outcomes"]));
        for (target, code) in targets.iter().zip(row.as_array().expect("a row")) {
            let code = usize::try_from(code.as_u64().expect("a code")).expect("small");
            let (ts, rust) = (outcomes[code], outcome(&judge_target(target, decide, &[])));
            let case = || format!("{target:?}: TypeScript {ts}, Rust {rust} ({files})");
            self.compared += 1;
            self.same += usize::from(rust == ts);
            match (rust.starts_with("allow"), ts.starts_with("allow")) {
                // Both allow; the layer that says so may differ.
                (true, true) => {}
                (true, false) => self.looser.push(case()),
                (false, true) => self.stricter += 1,
                // Both refuse: the same reason, unless this side cannot read the name or the other one threw.
                (false, false) => {
                    if rust != ts
                        && !rust.contains("unparseable-host")
                        && !ts.contains("decision-error")
                    {
                        self.wrong.push(case());
                    }
                }
            }
        }
    }

    /// Compared, the same, stricter, looser.
    fn counts(&self) -> (usize, usize, usize, usize) {
        (self.compared, self.same, self.stricter, self.looser.len())
    }

    fn shown(list: &[String]) -> String {
        list[..list.len().min(40)].join("\n")
    }
}

/// The grid of store files, policies and targets, with the proxy's rules or without the gate of the session's tools.
fn grid(name: &str, which: Rules) -> Tally {
    let all = fixture();
    let policies = all["managed"].as_array().expect("policies");
    let dir = scratch(name);
    let mut tally = Tally::default();
    for pair in all["decisions"].as_array().expect("cases") {
        let (egress, whitelist) = stores(&dir, pair);
        for (policy, row) in policies
            .iter()
            .zip(pair["byManaged"].as_array().expect("rows"))
        {
            let managed = managed(policy);
            let decide = rules_with(&egress, &whitelist, managed.as_ref(), which);
            let files = format!(
                "egress {}, whitelist {}, policy {policy}",
                pair["egress"], pair["whitelist"]
            );
            tally.add_row(&all, row, &decide, &files);
        }
    }
    fs::remove_dir_all(&dir).expect("cleanup");
    tally
}

#[test]
fn no_target_the_typescript_refuses_is_allowed_and_an_allow_is_the_same_allow() {
    let tally = grid("egress-branch", Rules::Proxy);
    assert_eq!(
        tally.looser.len(),
        0,
        "looser than the TypeScript:\n{}",
        Tally::shown(&tally.looser)
    );
    assert!(tally.wrong.is_empty(), "{}", Tally::shown(&tally.wrong));
    // The numbers of the fixture as generated: a change in either side's rules shows here.
    assert_eq!(tally.counts(), (83_538, 45_851, 18_248, 0));
}

/// The test above can fail: with the rules of this crate alone the same grid has targets the TypeScript refuses.
#[test]
fn without_the_gate_of_the_session_tools_the_grid_has_looser_cases() {
    assert_eq!(
        grid("egress-ungated", Rules::CrateAlone).counts(),
        (83_538, 44_482, 18_049, 1_021)
    );
}

/// The policy file is read by each side's own reader (`managedConfig` and `load_policy`), and the decision is the
/// proxy's default one over the three files.
#[test]
fn a_policy_file_is_never_read_as_a_weaker_policy() {
    let all = fixture();
    let dir = scratch("egress-policy-files");
    let mut tally = Tally::default();
    // The one kind of stricter case only a policy file shows: a setting written twice makes the file unusable here.
    let mut twice = Tally::default();
    for case in all["policyFiles"].as_array().expect("cases") {
        let (egress, whitelist) = stores(&dir, case);
        let file = dir.join("managed-config.json");
        write_body(&file, case["policy"].as_str().expect("a policy file"));
        let loaded = load_policy(&PolicySources {
            machine: dir.join("no-machine-file.json"),
            variable: Some(file),
            registry: GroupPolicy::Absent,
        });
        let managed = loaded
            .policy
            .config()
            .and_then(ManagedConfig::egress_policy);
        let decide = rules(&egress, &whitelist, managed.as_ref());
        let files = format!(
            "policy file {}, egress {}, whitelist {}",
            case["policy"], case["egress"], case["whitelist"]
        );
        tally.add_row(&all, &case["row"], &decide, &files);
        if case["policy"]
            .as_str()
            .is_some_and(|p| p.matches("allowedHosts").count() == 2)
        {
            twice.add_row(&all, &case["row"], &decide, &files);
        }
    }
    fs::remove_dir_all(&dir).expect("cleanup");
    assert_eq!(twice.counts(), (273, 94, 163, 0));
    assert_eq!(
        tally.looser.len(),
        0,
        "looser than the TypeScript:\n{}",
        Tally::shown(&tally.looser)
    );
    assert!(tally.wrong.is_empty(), "{}", Tally::shown(&tally.wrong));
    assert_eq!(tally.counts(), (6_006, 4_802, 359, 0));
}

/// A case of the fixture: the rule it shows, the egress file, the whitelist file (`None`: no file; a text that starts
/// with `~` names the one file that holds the rest of it), the place of the policy in the fixture's list, the target.
type Case = (
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
    usize,
    &'static str,
);

const OFF: Option<&str> = Some(r#"{"posture":{"allowAll":false,"allowWebSearch":false}}"#);
const DANGER: Option<&str> = Some(r#"{"dangerMode":true,"alwaysAskHosts":["pinned.example"]}"#);
const USER_LIST: Option<&str> =
    Some(r#"{"allowHosts":["allowed.example","in.test"],"alwaysAskHosts":["pinned.example"]}"#);
/// The policy with `allowedHosts: ["*.example", "PyPI.org", "10.0.0.0/8", "::1", "x.io"]`.
const ORG_ALLOWS: usize = 4;
/// The policy with `deniedHosts: ["*.example", "example.org"]`.
const ORG_DENIES: usize = 5;

/// One case of each rule where the TypeScript allows and this side refuses. With no files at all, Allow all websites
/// is on.
const STRICTER: &[Case] = &[
    (
        "a target that is not its own host",
        None,
        None,
        0,
        "example.de@example.com",
    ),
    ("an address in another notation", None, None, 0, "0x7f.1"),
    ("a port out of range", None, None, 0, "example.com:99999"),
    ("a name over 253 characters", None, None, 0, "~aaaaaaaaaa"),
    (
        "an egress file that is not JSON",
        Some("not json"),
        None,
        0,
        "pypi.org",
    ),
    (
        "an egress file that is not an object",
        Some("[]"),
        None,
        0,
        "pypi.org",
    ),
    (
        "an allow list that is not a list",
        Some(r#"{"allowHosts":"allowed.example"}"#),
        None,
        0,
        "pypi.org",
    ),
    (
        "an always-ask entry that cannot be read",
        Some(r#"{"dangerMode":true,"alwaysAskHosts":["*.org",7]}"#),
        None,
        0,
        "pypi.org",
    ),
    (
        "a whitelist file that is not JSON",
        None,
        Some("not json"),
        0,
        "pypi.org",
    ),
    (
        "a posture that is not a boolean",
        None,
        Some(r#"{"posture":{"allowAll":"no"}}"#),
        0,
        "pypi.org",
    ),
    (
        "danger mode is the literal true",
        Some(r#"{"dangerMode":1}"#),
        OFF,
        0,
        "pypi.org",
    ),
    ("a metadata address", None, None, 0, "169.254.169.254"),
    ("a metadata name", None, None, 0, "metadata.google.internal"),
    (
        "a metadata address under danger mode",
        DANGER,
        OFF,
        0,
        "169.254.170.2",
    ),
    (
        "a metadata address under a block of the whitelist",
        None,
        Some("~0x7f.1"),
        0,
        "169.254.170.2",
    ),
    (
        "a metadata name under a wildcard of the whitelist",
        None,
        Some("~0x7f.1"),
        0,
        "metadata.goog",
    ),
    (
        "a public IPv6 address under Allow all websites",
        None,
        None,
        0,
        "2001:db8::1",
    ),
    ("the unspecified IPv6 address", None, None, 0, "::"),
    (
        "a public IPv4 address inside an IPv6 one",
        None,
        None,
        0,
        "[::ffff:203.0.113.9]:443",
    ),
    (
        "an internationalized top-level name",
        None,
        None,
        0,
        "example.xn--p1ai",
    ),
    (
        "a subdomain of an always-ask host",
        DANGER,
        None,
        0,
        "sub.pinned.example",
    ),
    (
        "an always-ask host in capitals",
        Some(r#"{"dangerMode":true,"alwaysAskHosts":["Pinned.Example"]}"#),
        None,
        0,
        "pinned.example",
    ),
    (
        "a subdomain of a host the organization denies",
        None,
        None,
        ORG_DENIES,
        "api.example.org",
    ),
    (
        "a wildcard on the organization's deny list",
        None,
        None,
        ORG_DENIES,
        "other.example",
    ),
    (
        "a whitelist entry with a scope that cannot be read",
        None,
        Some("~0x7f.1"),
        0,
        "z.us",
    ),
    (
        "a whitelist entry with a call budget that cannot be read",
        None,
        Some("~0x7f.1"),
        0,
        "x.io",
    ),
];

/// One case of each list entry the TypeScript takes as written and refuses, and so does this side.
const AS_WRITTEN: &[Case] = &[
    (
        "a wildcard in the user's allow list",
        Some("~*.in.test"),
        OFF,
        0,
        "a.in.test",
    ),
    (
        "the wildcard's own name",
        Some("~*.in.test"),
        OFF,
        0,
        "in.test",
    ),
    (
        "an allow entry with a port",
        Some("~*.in.test"),
        OFF,
        0,
        "pypi.org",
    ),
    (
        "an allow entry in capitals",
        Some("~*.in.test"),
        OFF,
        0,
        "allowed.example",
    ),
    (
        "an allow entry with spaces around it",
        Some("~*.in.test"),
        OFF,
        0,
        "out.test",
    ),
    (
        "an allow entry that is a block",
        Some("~*.in.test"),
        OFF,
        0,
        "10.1.2.3",
    ),
    (
        "an allow entry that is a URL",
        Some("~*.in.test"),
        OFF,
        0,
        "github.com",
    ),
    (
        "an IPv6 allow entry without brackets",
        Some("~[2001:db8::1]"),
        OFF,
        0,
        "fd00::5",
    ),
    (
        "an IPv4 block of the whitelist for an IPv6 address",
        None,
        Some("~*.listed.example"),
        0,
        "[::ffff:10.0.0.1]:80",
    ),
    (
        "a whitelist entry that is a URL",
        None,
        Some("~0x7f.1"),
        0,
        "github.com",
    ),
    (
        "a whitelist entry with a port",
        None,
        Some("~0x7f.1"),
        0,
        "example.de",
    ),
    (
        "a whitelist address in another notation",
        None,
        Some("~0x7f.1"),
        0,
        "127.0.0.1",
    ),
    (
        "an IPv6 whitelist address for an IPv4 one",
        None,
        Some("~0x7f.1"),
        0,
        "8.8.4.4",
    ),
    (
        "a whitelist address written with a leading zero",
        None,
        Some("~*.listed.example"),
        0,
        "8.0.0.1",
    ),
    (
        "a leading zero in a later part of a whitelist address",
        None,
        Some("~*.listed.example"),
        0,
        "192.168.8.1",
    ),
    (
        "a whitelist address of four parts with leading zeros",
        None,
        Some("~0x7f.1"),
        0,
        "192.168.8.1",
    ),
    (
        "a wildcard on the organization's allow list",
        USER_LIST,
        OFF,
        ORG_ALLOWS,
        "allowed.example",
    ),
    (
        "a block on the organization's allow list",
        None,
        Some("~*.listed.example"),
        ORG_ALLOWS,
        "10.1.2.3",
    ),
];

/// The whitelist file with Allow all websites on and entries that name a target only when read loosely.
const LOOSE: Option<&str> = Some("~github.com:443");

/// One case of each rule where a whitelist entry that does not name the target as written is passed over, and the
/// next rule decides on both sides.
const FALLS_THROUGH: &[Case] = &[
    ("an entry with a port", None, LOOSE, 0, "github.com"),
    ("an entry that is a URL", None, LOOSE, 0, "allowed.example"),
    (
        "an entry with a port beside the same name as written",
        None,
        LOOSE,
        0,
        "pypi.org",
    ),
    (
        "an entry with a port for an IPv6 address",
        None,
        LOOSE,
        0,
        "::1",
    ),
    (
        "an entry with a port for a host the organization denies",
        None,
        LOOSE,
        1,
        "github.com",
    ),
    (
        "an entry with a port for an always-ask host",
        DANGER,
        LOOSE,
        0,
        "pinned.example",
    ),
    (
        "an entry with a port under a policy that forbids Allow all websites",
        None,
        LOOSE,
        2,
        "github.com",
    ),
    (
        "an address entry in another notation",
        None,
        LOOSE,
        0,
        "192.168.0.5",
    ),
];

#[test]
fn a_whitelist_entry_read_loosely_lets_the_next_rule_decide() {
    let all = fixture();
    let dir = scratch("egress-falls-through");
    for case in FALLS_THROUGH {
        let (ts, rust) = both(&all, &dir, case);
        assert_eq!(outcome(&rust), ts, "{}", case.0);
    }
    fs::remove_dir_all(&dir).expect("cleanup");
}

/// What both sides say to a case of the fixture.
fn both(all: &Value, dir: &Path, case: &Case) -> (String, ProxyDecision) {
    let &(rule, egress, whitelist, policy, target) = case;
    let is = |body: &Value, want: Option<&str>| match (body.as_str(), want) {
        (None, None) => true,
        (Some(body), Some(want)) => want
            .strip_prefix('~')
            .map_or(body == want, |part| body.contains(part)),
        _ => false,
    };
    let pairs = all["decisions"].as_array().expect("cases");
    let mut found = pairs
        .iter()
        .filter(|p| is(&p["egress"], egress) && is(&p["whitelist"], whitelist));
    let (Some(pair), None) = (found.next(), found.next()) else {
        panic!("{rule}: not one pair of files in the fixture");
    };
    let targets = texts(&all["targets"]);
    let named = |t: &&str| {
        target
            .strip_prefix('~')
            .map_or(*t == target, |part| t.starts_with(part))
    };
    let column = targets.iter().position(named).expect("a target");
    let code = pair["byManaged"][policy][column].as_u64().expect("a code");
    let ts = texts(&all["outcomes"])[usize::try_from(code).expect("small")].to_owned();
    let (egress, whitelist) = stores(dir, pair);
    let managed = managed(&all["managed"][policy]);
    let decide = rules(&egress, &whitelist, managed.as_ref());
    (ts, judge_target(targets[column], &decide, &[]))
}

#[test]
fn each_stricter_rule_has_a_case_the_typescript_allows() {
    let all = fixture();
    let dir = scratch("egress-stricter");
    for case in STRICTER {
        let (ts, rust) = both(&all, &dir, case);
        assert!(ts.starts_with("allow"), "{}: TypeScript {ts}", case.0);
        assert_eq!(rust.action, Action::Deny, "{}: {rust:?}", case.0);
    }
    fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn a_list_entry_opens_what_it_opens_as_written() {
    let all = fixture();
    let dir = scratch("egress-as-written");
    for case in AS_WRITTEN {
        let (ts, rust) = both(&all, &dir, case);
        assert_eq!(ts, "deny|prompt-not-auto-allowed|host", "{}", case.0);
        assert_eq!(outcome(&rust), ts, "{}", case.0);
    }
    fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn a_target_is_the_same_host_or_has_none_here() {
    let all = fixture();
    for (target, ts) in texts(&all["targets"]).iter().zip(texts(&all["normalize"])) {
        let rust = target_host(target);
        // The TypeScript leaves a bracketed address with a dotted tail as it came and hands it to the URL parser.
        let bracketed = ts.starts_with('[');
        assert!(
            rust.as_deref().is_none_or(|h| h == ts || bracketed),
            "{target:?}: TypeScript {ts:?}, Rust {rust:?}"
        );
        assert!(!(ts.is_empty() && rust.is_some()), "{target:?}");
    }
}

#[test]
fn a_dns_packet_gives_the_same_name_or_none_and_the_same_refusal() {
    let all = fixture();
    for case in all["dns"].as_array().expect("packets") {
        let packet = bytes(&case["packet"]);
        let ts = case["name"].as_str().expect("a name");
        let rust = dns::parse_query(&packet).map(|q| q.name);
        assert!(
            rust.as_deref().is_none_or(|name| name == ts),
            "{}: TypeScript {ts:?}, Rust {rust:?}",
            case["packet"]
        );
        // REFUSED, the id and the recursion bit of the query, no records.
        let (refused, want) = (dns::refusal(&packet), bytes(&case["refusal"]));
        let head = refused.len().min(12);
        assert_eq!(refused[..head], want[..head], "{}", case["packet"]);
        assert!(want.starts_with(&refused), "{}", case["packet"]);
    }
}

#[test]
fn the_host_of_a_request_line_is_the_same_or_empty() {
    let all = fixture();
    for case in all["absolute"].as_array().expect("lines") {
        let line = case["line"].as_str().expect("a line");
        let (ts, rust) = (
            case["host"].as_str().expect("a host"),
            host_from_absolute_uri(line),
        );
        assert!(
            rust.is_empty() || rust == ts,
            "{line:?}: TypeScript {ts:?}, Rust {rust:?}"
        );
    }
}

#[test]
fn a_refusal_is_the_same_audit_record() {
    let all = fixture();
    for case in all["audit"].as_array().expect("events") {
        let (event, want) = (&case["event"], &case["audit"]);
        let decision = &event["decision"];
        let audit = block_audit(&ProxyEvent {
            channel: if event["channel"] == "dns" {
                Channel::Dns
            } else {
                Channel::Connect
            },
            decision: ProxyDecision {
                action: if decision["action"] == "allow" {
                    Action::Allow
                } else {
                    Action::Deny
                },
                host: decision["host"].as_str().expect("a host").to_owned(),
                reason: decision["reason"].as_str().expect("a reason").to_owned(),
                via: None,
            },
        });
        let got = audit.map_or(Value::Null, |a| {
            serde_json::json!({ "type": a.kind, "tool": a.tool, "host": a.host, "reason": a.reason })
        });
        assert_eq!(&got, want, "{event}");
    }
}
