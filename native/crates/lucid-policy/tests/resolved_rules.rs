// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! The ask path, the remembered answers, the proxy from the environment and the requests LUCID sends itself. Port of
//! `desktop/resolved_app.test.ts` and `desktop/resolved_lists.test.ts`.

use std::fs;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lucid_policy::egress_policy::{
    EgressChoice, EgressDecision, EgressStore, RememberKind, load_egress, record_egress_at,
};
use lucid_policy::json::Value;
use lucid_policy::managed_config::ManagedEgressPolicy;
use lucid_policy::network_whitelist::{
    EntryKind, NetZone, TrustScope, WhitelistContext, WhitelistEntry, WhitelistStore,
    load_whitelist, sanitize_store, upsert_entry,
};
use lucid_policy::resolved::{
    CheckError, Checked, LOOKUP_TIMEOUT, Lists, ProxyEnv, Rank, Resolver, address_verdict,
    checked_address, decide_looked_up, decide_resolved, look_up, system_resolver,
};

const URL: &str = "https://git.corp.example/";
const CORP: &str = r#"{"version":1,"posture":{"allowAll":false,"allowWebSearch":true},"entries":[{"id":"g","kind":"domain","pattern":"git.corp.example","zone":"external","scope":"always"}]}"#;
const EMPTY: &str =
    r#"{"version":1,"posture":{"allowAll":false,"allowWebSearch":true},"entries":[]}"#;

fn store(json: &str) -> WhitelistStore {
    sanitize_store(&Value::parse(json).expect("a store"))
}

fn addresses(list: &[&str]) -> Vec<SocketAddr> {
    list.iter()
        .map(|a| SocketAddr::new(a.parse::<IpAddr>().expect("an address"), 0))
        .collect()
}

/// A resolver that answers `list` for every name, and records the names asked.
fn at(list: &[&str]) -> (Resolver, Arc<Mutex<Vec<String>>>) {
    let answer = addresses(list);
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&asked);
    let resolver: Resolver = Arc::new(move |name| {
        seen.lock().expect("lock").push(name);
        let answer = answer.clone();
        Box::pin(async move { Ok(answer) })
    });
    (resolver, asked)
}

fn gone() -> Resolver {
    Arc::new(|_| Box::pin(async { Err(io::Error::from(io::ErrorKind::NotFound)) }))
}

fn no_proxy() -> ProxyEnv {
    ProxyEnv::from_values("", "", "", "")
}

struct Home(PathBuf);
impl Home {
    fn new(tag: &str, whitelist: &str) -> Self {
        let p = std::env::temp_dir().join(format!("lucid-resolved-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).expect("temp dir");
        fs::write(p.join("netwl.json"), whitelist).expect("write");
        Home(p)
    }
    fn netwl(&self) -> PathBuf {
        self.0.join("netwl.json")
    }
    fn egress(&self) -> PathBuf {
        self.0.join("egress.json")
    }
    async fn ask(&self, url: &str, resolve: &Resolver) -> EgressDecision {
        let (ctx, whitelist, egress) = (
            WhitelistContext::default(),
            load_whitelist(&self.netwl()),
            load_egress(&self.egress()),
        );
        let lists = Lists {
            ctx: &ctx,
            managed: None,
            whitelist: &whitelist,
            egress: &egress,
        };
        decide_looked_up(url, lists, resolve, &no_proxy()).await
    }
    fn record(&self, url: &str, choice: EgressChoice, remember: Option<RememberKind>) {
        record_egress_at(&self.egress(), &self.netwl(), url, choice, remember).expect("saved");
    }
    async fn check(&self, url: &str, resolve: &Resolver) -> Result<Checked, CheckError> {
        let (ctx, whitelist, egress) = (
            WhitelistContext::default(),
            load_whitelist(&self.netwl()),
            load_egress(&self.egress()),
        );
        let lists = Lists {
            ctx: &ctx,
            managed: None,
            whitelist: &whitelist,
            egress: &egress,
        };
        checked_address(url, lists, resolve, &no_proxy()).await
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn verdict(d: &EgressDecision) -> &str {
    d.verdict.as_str()
}

#[tokio::test]
async fn the_ask_path_looks_the_name_up_once_and_judges_the_addresses() {
    let home = Home::new("ask", CORP);
    let (resolve, asked) = at(&["10.1.2.3"]);
    let d = home.ask(URL, &resolve).await;
    assert_eq!(
        (verdict(&d), d.question.as_deref(), d.remember),
        (
            "prompt",
            Some("git.corp.example is at 10.1.2.3 on your local network"),
            Some(RememberKind::Local)
        )
    );
    // A name refused by itself is not looked up.
    assert_eq!(
        verdict(&home.ask("https://example.org/", &resolve).await),
        "prompt"
    );
    assert_eq!(*asked.lock().expect("lock"), ["git.corp.example"]);
}

#[tokio::test]
async fn a_name_that_cannot_be_looked_up_says_so_and_allow_this_site_keeps_that() {
    let home = Home::new("nolookup", CORP);
    let a = home.ask(URL, &gone()).await;
    assert_eq!(
        (verdict(&a), a.question.as_deref()),
        ("prompt", Some("LUCID could not look up git.corp.example"))
    );
    home.record(URL, EgressChoice::AllowSite, a.remember);
    assert_eq!(verdict(&home.ask(URL, &gone()).await), "allow");
    let (local, _) = at(&["10.1.2.3"]);
    assert_eq!(verdict(&home.ask(URL, &local).await), "prompt");
}

#[tokio::test]
async fn an_answer_for_the_local_network_does_not_cover_the_name_moving_to_this_machine() {
    let home = Home::new("moves", CORP);
    let (local, _) = at(&["10.1.2.3"]);
    let (here, _) = at(&["127.0.0.1"]);
    let a = home.ask(URL, &local).await;
    home.record(URL, EgressChoice::AllowSite, a.remember);
    assert_eq!(verdict(&home.ask(URL, &local).await), "allow");
    let c = home.ask(URL, &here).await;
    assert_eq!(
        (verdict(&c), c.remember),
        ("prompt", Some(RememberKind::Loopback))
    );
}

#[tokio::test]
async fn always_ask_takes_back_an_answer_for_the_local_network() {
    let home = Home::new("takeback", EMPTY);
    home.record(URL, EgressChoice::AllowSite, Some(RememberKind::Local));
    let (local, _) = at(&["10.1.2.3"]);
    assert_eq!(verdict(&home.ask(URL, &local).await), "allow");
    home.record(URL, EgressChoice::AskSite, None);
    let (public, _) = at(&["93.184.215.14"]);
    assert_eq!(verdict(&home.ask(URL, &public).await), "prompt");
    let kept = load_whitelist(&home.netwl())
        .entries
        .iter()
        .filter(|e| {
            e.local_address.is_some() || e.loopback_address.is_some() || e.no_lookup.is_some()
        })
        .count();
    assert_eq!(kept, 0);
}

#[tokio::test]
async fn allow_this_site_is_kept_on_the_users_entry_or_on_a_new_one() {
    let home = Home::new("kept", CORP);
    home.record(URL, EgressChoice::AllowSite, Some(RememberKind::Local));
    home.record(
        "https://build.corp.example/",
        EgressChoice::AllowSite,
        Some(RememberKind::Local),
    );
    let entries = load_whitelist(&home.netwl()).entries;
    let marked: Vec<(&str, &str)> = entries
        .iter()
        .filter(|e| e.local_address == Some(true))
        .map(|e| (e.id.as_str(), e.pattern.as_str()))
        .collect();
    assert_eq!(
        marked,
        [
            ("g", "git.corp.example"),
            ("local_build.corp.example", "build.corp.example")
        ]
    );
    let (local, _) = at(&["10.1.2.3"]);
    for url in [URL, "https://build.corp.example/"] {
        assert_eq!(verdict(&home.ask(url, &local).await), "allow", "{url}");
    }
}

#[tokio::test]
async fn after_the_choice_to_allow_every_site_a_name_that_cannot_be_looked_up_asks_no_more() {
    let home = Home::new("danger", EMPTY);
    fs::write(
        home.egress(),
        r#"{"dangerMode":true,"alwaysAskHosts":["pinned.corp.example"]}"#,
    )
    .expect("write");
    assert_eq!(verdict(&home.ask(URL, &gone()).await), "allow");
    assert_eq!(
        verdict(&home.ask("https://pinned.corp.example/", &gone()).await),
        "prompt"
    );
}

#[tokio::test]
async fn a_name_the_networks_name_service_blocks_is_refused_without_a_question() {
    let home = Home::new("blocked", r#"{"entries":[]}"#);
    let (zero, _) = at(&["0.0.0.0"]);
    let d = home.ask("https://example.com/", &zero).await;
    assert_eq!(verdict(&d), "prompt");
    assert_eq!((d.refused.is_some(), d.question), (true, None));
}

#[tokio::test]
async fn a_request_a_proxy_from_the_environment_carries_is_judged_by_name_with_no_lookup() {
    let (ctx, whitelist, egress) = (
        WhitelistContext::default(),
        store(CORP),
        EgressStore::default(),
    );
    let lists = Lists {
        ctx: &ctx,
        managed: None,
        whitelist: &whitelist,
        egress: &egress,
    };
    let (resolve, asked) = at(&["10.1.2.3"]);
    let proxy = ProxyEnv::from_values("", "", "http://proxy.corp.example:3128", "");
    assert_eq!(
        verdict(&decide_looked_up(URL, lists, &resolve, &proxy).await),
        "allow"
    );
    let checked = checked_address(URL, lists, &resolve, &proxy)
        .await
        .expect("sent");
    assert_eq!(checked, Checked::AsIs);
    assert_eq!(*asked.lock().expect("lock"), Vec::<String>::new());
}

#[test]
fn the_proxy_variables_are_read_as_the_http_client_reads_them() {
    let p = "http://proxy.corp.example:3128";
    let https = "https://api.example.com/x";
    // all_proxy, http_proxy, https_proxy, no_proxy, url, carried
    let cases = [
        ("", "", p, "", https, true),
        (p, "", "", "", https, true),
        ("", p, "", "", https, false),
        ("", p, "", "", "http://api.example.com/", true),
        ("", "", p, "", "wss://api.example.com/", true),
        ("", "", p, "example.com", https, false),
        ("", "", p, ".example.com", https, false),
        ("", "", p, "x.org, api.example.com", https, false),
        ("", "", p, "*", https, false),
        ("", "", p, "example.org", https, true),
        ("", "", p, "notexample.com", https, true),
        ("", "", p, "10.0.0.0/8", "https://10.1.2.3/", false),
        ("", "", p, "::1", "https://[::1]/", false),
        // The client reads an entry with a port as a name no host has.
        ("", "", p, "example.com:443", https, true),
        ("", "", "", "", https, false),
        ("", "", p, "", "ftp://api.example.com/", false),
        ("", "", p, "", "not a url", false),
    ];
    for (all, http, https, no, url, carried) in cases {
        let env = ProxyEnv::from_values(all, http, https, no);
        assert_eq!(
            env.carries(url),
            carried,
            "{all:?} {http:?} {https:?} {no:?} {url}"
        );
    }
}

#[tokio::test]
async fn a_request_lucid_sends_itself_is_refused_at_an_address_that_would_ask() {
    let home = Home::new("own", CORP);
    let url = "https://imgen.example.com/a.jpeg";
    let refused = |r: Result<Checked, CheckError>| match r {
        Err(CheckError::Refused { address, .. }) => address,
        other => panic!("{other:?}"),
    };
    let (local, _) = at(&["10.1.2.3"]);
    assert_eq!(refused(home.check(url, &local).await), "10.1.2.3");
    let (mixed, _) = at(&["93.184.215.14", "10.1.2.3"]);
    assert_eq!(refused(home.check(url, &mixed).await), "10.1.2.3");
    let public = ["93.184.215.14", "2606:4700::1111"];
    let (resolve, _) = at(&public);
    assert_eq!(
        home.check(url, &resolve).await.expect("sent"),
        Checked::Pinned(addresses(&public))
    );
    assert!(matches!(
        home.check(url, &gone()).await,
        Err(CheckError::Lookup(_))
    ));
}

#[tokio::test]
async fn an_address_typed_as_is_is_judged_as_itself_and_sent_as_it_is() {
    let home = Home::new("literal", CORP);
    let (resolve, asked) = at(&["10.1.2.3"]);
    for url in ["https://10.0.0.5/a.jpeg", "https://169.254.169.254/a.jpeg"] {
        assert!(
            matches!(
                home.check(url, &resolve).await,
                Err(CheckError::Refused { .. })
            ),
            "{url}"
        );
    }
    let checked = home.check("https://93.184.215.14/a.jpeg", &resolve).await;
    assert_eq!(checked.expect("sent"), Checked::AsIs);
    assert_eq!(*asked.lock().expect("lock"), Vec::<String>::new());
}

#[tokio::test]
async fn a_local_address_is_refused_while_the_always_ask_list_cannot_be_read() {
    let home = Home::new("unread", r#"{"entries":[]}"#);
    fs::write(home.egress(), "{").expect("write");
    let url = "https://imgen.example.com/a.jpeg";
    let (local, _) = at(&["10.1.2.3"]);
    assert!(home.check(url, &local).await.is_err());
    let (public, _) = at(&["93.184.215.14"]);
    assert!(home.check(url, &public).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn a_lookup_that_does_not_finish_ends_at_the_time_limit() {
    let never: Resolver = Arc::new(|_| Box::pin(std::future::pending()));
    let start = tokio::time::Instant::now();
    let err = look_up(&never, "slow.example.com")
        .await
        .expect_err("timed out");
    assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    assert_eq!(start.elapsed(), LOOKUP_TIMEOUT);
    let (none, _) = at(&[]);
    assert!(look_up(&none, "empty.example.com").await.is_err());
}

#[tokio::test]
async fn the_system_resolver_answers_for_this_machine() {
    let start = Instant::now();
    let found = look_up(&system_resolver(), "localhost")
        .await
        .expect("localhost");
    assert!(found.iter().all(|a| a.ip().is_loopback()), "{found:?}");
    assert!(start.elapsed() < Duration::from_secs(5));
}

fn entry(pattern: &str) -> WhitelistEntry {
    WhitelistEntry::new(
        "a",
        EntryKind::Domain,
        pattern,
        NetZone::Internal,
        TrustScope::Always,
    )
}

#[test]
fn an_entry_replaced_by_id_keeps_the_answers_for_the_same_name_only() {
    let mut first = entry("git.corp.example");
    first.local_address = Some(true);
    first.no_lookup = Some(true);
    let held = upsert_entry(&store(EMPTY), &first);
    let again = upsert_entry(&held, &entry("Git.corp.example"));
    assert_eq!(
        (again.entries[0].local_address, again.entries[0].no_lookup),
        (Some(true), Some(true))
    );
    // Naming the field takes the answer back.
    let mut named = entry("git.corp.example");
    named.local_address = Some(false);
    let named = upsert_entry(&held, &named);
    assert_eq!(
        (named.entries[0].local_address, named.entries[0].no_lookup),
        (None, Some(true))
    );
    let other = upsert_entry(&held, &entry("wiki.corp.example"));
    assert_eq!(other.entries[0].local_address, None);
}

#[test]
fn of_several_addresses_the_most_serious_reason_is_shown() {
    let (ctx, whitelist, egress) = (
        WhitelistContext::default(),
        store(CORP),
        EgressStore::default(),
    );
    let lists = Lists {
        ctx: &ctx,
        managed: None,
        whitelist: &whitelist,
        egress: &egress,
    };
    let shown = |list: &[&str]| {
        let d = decide_resolved(URL, lists, list);
        (d.question, d.refused.is_some())
    };
    let meta = "git.corp.example is at 169.254.169.254, the address of a cloud metadata service";
    assert_eq!(
        shown(&["10.1.2.3", "169.254.169.254"]).0.as_deref(),
        Some(meta)
    );
    assert_eq!(
        shown(&["10.1.2.3", "127.0.0.1"]).0.as_deref(),
        Some("git.corp.example is at 127.0.0.1 on your local network")
    );
    assert_eq!(shown(&["169.254.169.254", "0.0.0.0"]), (None, true));
    // Of equally serious ones the first.
    assert_eq!(
        shown(&["10.1.2.3", "192.168.1.1"]).0.as_deref(),
        Some("git.corp.example is at 10.1.2.3 on your local network")
    );
}

#[test]
fn an_ipv4_address_inside_an_ipv6_one_is_held_back_as_that_address() {
    let (ctx, whitelist, egress) = (
        WhitelistContext::default(),
        store(r#"{"entries":[]}"#),
        EgressStore::default(),
    );
    let denied = ManagedEgressPolicy {
        denied_hosts: lucid_policy::managed_config::PolicyList::Strings(vec!["10.0.0.0/8".into()]),
        ..ManagedEgressPolicy::default()
    };
    let lists = Lists {
        ctx: &ctx,
        managed: Some(&denied),
        whitelist: &whitelist,
        egress: &egress,
    };
    // Mapped, translated, both translation prefixes, 6to4 and compatible.
    let forms = |v4: [u8; 4]| {
        let [a, b, c, d] = v4;
        let (hi, lo) = (u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d]));
        [
            format!("::ffff:{a}.{b}.{c}.{d}"),
            format!("::ffff:0:{a}.{b}.{c}.{d}"),
            format!("64:ff9b::{a}.{b}.{c}.{d}"),
            format!("64:ff9b:1::{a}.{b}.{c}.{d}"),
            format!("2002:{hi:x}:{lo:x}::1"),
            format!("::{a}.{b}.{c}.{d}"),
        ]
    };
    for address in forms([10, 1, 2, 3])
        .iter()
        .chain(&forms([169, 254, 169, 254]))
    {
        let ask = address_verdict("example.com", address, lists).expect_err(address);
        assert_eq!(ask.rank, Rank::Listed, "{address}: {ask:?}");
    }
    for address in forms([127, 0, 0, 1]) {
        let lists = Lists {
            whitelist: &store(EMPTY),
            managed: None,
            ..lists
        };
        let ask = address_verdict("example.com", &address, lists).expect_err(&address);
        assert_eq!(ask.remember, Some(RememberKind::Loopback), "{address}");
    }
}

#[test]
fn a_text_that_is_not_an_address_holds_the_request_back() {
    let (ctx, whitelist, egress) = (
        WhitelistContext::default(),
        store(r#"{"entries":[]}"#),
        EgressStore::default(),
    );
    let lists = Lists {
        ctx: &ctx,
        managed: None,
        whitelist: &whitelist,
        egress: &egress,
    };
    for text in [
        "",
        "example.com",
        "1.2.3",
        "010.1.1.1",
        "0x7f.1",
        " 8.8.8.8",
        "[::1]",
        "::g",
    ] {
        let ask = address_verdict("example.com", text, lists).expect_err(text);
        assert_eq!(ask.rank, Rank::Listed, "{text:?}");
    }
    // A zone is not part of the address.
    let ask = address_verdict("printer.local", "fe80::1%2", lists);
    assert_eq!(ask, Ok(()));
}

#[test]
fn an_ipv6_address_reads_the_same_with_a_dotted_tail_and_a_hex_one() {
    let (ctx, whitelist, egress) = (
        WhitelistContext::default(),
        store(EMPTY),
        EgressStore::default(),
    );
    let lists = Lists {
        ctx: &ctx,
        managed: None,
        whitelist: &whitelist,
        egress: &egress,
    };
    let dotted = address_verdict("example.com", "64:ff9b:1:b75f::10.1.2.3", lists);
    let hex = address_verdict("example.com", "64:ff9b:1:b75f::a01:203", lists);
    assert!(dotted.is_err());
    assert_eq!(dotted, hex);
}

#[test]
fn a_managed_list_that_cannot_be_read_holds_back_every_address() {
    let (ctx, whitelist, egress) = (
        WhitelistContext::default(),
        store(EMPTY),
        EgressStore::default(),
    );
    let bad = ManagedEgressPolicy {
        denied_hosts: lucid_policy::managed_config::PolicyList::Strings(vec![
            "exa mple.org".into(),
        ]),
        ..ManagedEgressPolicy::default()
    };
    let lists = Lists {
        ctx: &ctx,
        managed: Some(&bad),
        whitelist: &whitelist,
        egress: &egress,
    };
    let ask = address_verdict("example.com", "93.184.215.14", lists).expect_err("held back");
    assert_eq!(ask.rank, Rank::Listed);
}
