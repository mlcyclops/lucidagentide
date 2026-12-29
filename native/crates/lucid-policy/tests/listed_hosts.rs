// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! A name of `allowHosts` is decided by the proxy by its name, whatever address it has, except an address the
//! organization's denied list holds. No other name is. The lists and the resolver are handed in; every socket is on
//! `127.0.0.1`.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use lucid_policy::egress_policy::{EgressStore, EgressVerdict};
use lucid_policy::egress_proxy::{Bind, Decide, EgressProxy, Options, decide_for_child};
use lucid_policy::json::Value;
use lucid_policy::managed_config::{ManagedEgressPolicy, PolicyList};
use lucid_policy::network_whitelist::{WhitelistContext, WhitelistStore, sanitize_store};
use lucid_policy::resolved::{Lists, Resolver};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};

/// The addresses a name is looked up to: private IPv4, shared (100.64/10), unique local, link local, loopback of both
/// families, unspecified, metadata, public, a mix.
const ADDRESSES: [&[&str]; 10] = [
    &["10.0.0.28"],
    &["100.64.0.1"],
    &["fd00::1"],
    &["fe80::1"],
    &["127.0.0.1"],
    &["::1"],
    &["0.0.0.0"],
    &["169.254.169.254"],
    &["93.184.215.14"],
    &["93.184.215.14", "10.0.0.28", "169.254.169.254"],
];

#[derive(Default)]
struct Kind {
    host: &'static str,
    listed: &'static [&'static str],
    ask: &'static [&'static str],
    whitelisted: bool,
    allow_all: bool,
    danger: bool,
    org_allows: Option<&'static str>,
    org_denies: Option<&'static str>,
}

struct Held {
    whitelist: WhitelistStore,
    egress: EgressStore,
    managed: Option<ManagedEgressPolicy>,
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

/// An organization's policy with at most one allowed and one denied entry.
fn policy(allows: Option<&str>, denies: Option<&str>) -> ManagedEgressPolicy {
    let list =
        |one: Option<&str>| one.map_or(PolicyList::Unset, |h| PolicyList::Strings(strings(&[h])));
    ManagedEgressPolicy {
        allowed_hosts: list(allows),
        denied_hosts: list(denies),
        disable_danger_mode: false,
        lock: false,
    }
}

impl Kind {
    fn held(&self) -> Held {
        let entry = if self.whitelisted {
            format!(
                r#"{{"id":"w","kind":"domain","pattern":"{}","zone":"external","scope":"always"}}"#,
                self.host
            )
        } else {
            String::new()
        };
        let json = format!(
            r#"{{"version":1,"posture":{{"allowAll":{},"allowWebSearch":true}},"entries":[{entry}]}}"#,
            self.allow_all
        );
        let managed = (self.org_allows.is_some() || self.org_denies.is_some())
            .then(|| policy(self.org_allows, self.org_denies));
        Held {
            whitelist: sanitize_store(&Value::parse(&json).expect("a store")),
            egress: EgressStore {
                danger_mode: self.danger,
                allow_hosts: strings(self.listed),
                always_ask_hosts: strings(self.ask),
                unreadable: false,
                bad_pins: Vec::new(),
            },
            managed,
        }
    }
}

impl Held {
    fn allows(&self, host: &str, addresses: &[String]) -> bool {
        let ctx = WhitelistContext::default();
        let lists = Lists {
            ctx: &ctx,
            managed: self.managed.as_ref(),
            whitelist: &self.whitelist,
            egress: &self.egress,
        };
        decide_for_child(host, lists, addresses).verdict == EgressVerdict::Allow
    }
}

const L: &[&str] = &["listed.test"];

/// Each row: the kind of name, what this proxy decides before a lookup (by the name), and what it decides for each of
/// [`ADDRESSES`] (`a` allow, `p` refuse).
#[test]
#[expect(clippy::too_many_lines, reason = "one table")]
fn only_a_listed_name_is_decided_without_its_address() {
    let listed = || Kind {
        host: "listed.test",
        listed: L,
        ..Kind::default()
    };
    let other = |host| Kind {
        host,
        ..Kind::default()
    };
    let rows: Vec<(&str, Kind, bool, &str)> = vec![
        ("listed", listed(), true, "aaaaaaaaaa"),
        (
            "listed, whitelisted",
            Kind {
                whitelisted: true,
                ..listed()
            },
            true,
            "aaaaaaaaaa",
        ),
        (
            "listed, allow all",
            Kind {
                allow_all: true,
                ..listed()
            },
            true,
            "aaaaaaaaaa",
        ),
        (
            "listed, danger",
            Kind {
                danger: true,
                ..listed()
            },
            true,
            "aaaaaaaaaa",
        ),
        (
            "listed, organization allows",
            Kind {
                org_allows: Some("listed.test"),
                ..listed()
            },
            true,
            "aaaaaaaaaa",
        ),
        (
            "listed, always ask",
            Kind { ask: L, ..listed() },
            false,
            "pppppppppp",
        ),
        (
            "listed, always ask, whitelisted",
            Kind {
                ask: L,
                whitelisted: true,
                ..listed()
            },
            true,
            "ppppppppap",
        ),
        (
            "listed, organization denies",
            Kind {
                org_denies: Some("listed.test"),
                ..listed()
            },
            false,
            "pppppppppp",
        ),
        (
            "listed, organization denies an address block",
            Kind {
                org_denies: Some("10.0.0.0/8"),
                ..listed()
            },
            true,
            "paaaaapaap",
        ),
        (
            "listed, denied block, whitelisted",
            Kind {
                org_denies: Some("10.0.0.0/8"),
                whitelisted: true,
                ..listed()
            },
            true,
            "paaaaapaap",
        ),
        (
            "listed, denied block, allow all",
            Kind {
                org_denies: Some("10.0.0.0/8"),
                allow_all: true,
                ..listed()
            },
            true,
            "paaaaapaap",
        ),
        (
            "listed, denied block, danger",
            Kind {
                org_denies: Some("10.0.0.0/8"),
                danger: true,
                ..listed()
            },
            true,
            "paaaaapaap",
        ),
        (
            "listed, denied address",
            Kind {
                org_denies: Some("10.0.0.28"),
                ..listed()
            },
            true,
            "paaaaapaap",
        ),
        (
            "listed, denied address with a port",
            Kind {
                org_denies: Some("10.0.0.28:443"),
                ..listed()
            },
            true,
            "paaaaapaap",
        ),
        (
            "listed, denied address as IPv6",
            Kind {
                org_denies: Some("::ffff:10.0.0.28"),
                ..listed()
            },
            true,
            "paaaaapaap",
        ),
        (
            "listed, denied IPv6 address",
            Kind {
                org_denies: Some("fd00::1"),
                ..listed()
            },
            true,
            "aapaaapaaa",
        ),
        (
            "listed, denied link local block",
            Kind {
                org_denies: Some("169.254.0.0/16"),
                ..listed()
            },
            true,
            "aaaaaappap",
        ),
        (
            "listed, denied loopback block",
            Kind {
                org_denies: Some("127.0.0.0/8"),
                ..listed()
            },
            true,
            "aaaapapaaa",
        ),
        (
            "listed, denied all of IPv4",
            Kind {
                org_denies: Some("0.0.0.0/0"),
                ..listed()
            },
            true,
            "ppaapapppp",
        ),
        (
            "listed, denied another block",
            Kind {
                org_denies: Some("11.0.0.0/8"),
                ..listed()
            },
            true,
            "aaaaaapaaa",
        ),
        (
            "listed, denied another name",
            Kind {
                org_denies: Some("other.test"),
                ..listed()
            },
            true,
            "aaaaaaaaaa",
        ),
        (
            "listed, denied IPv6 block, which cannot be read",
            Kind {
                org_denies: Some("fd00::/8"),
                ..listed()
            },
            false,
            "pppppppppp",
        ),
        (
            "listed, denied entry that cannot be read",
            Kind {
                org_denies: Some("10.0.0.0/33"),
                ..listed()
            },
            false,
            "pppppppppp",
        ),
        (
            "listed address in a denied block",
            Kind {
                host: "10.0.0.28",
                listed: &["10.0.0.28"],
                org_denies: Some("10.0.0.0/8"),
                ..Kind::default()
            },
            false,
            "pppppppppp",
        ),
        (
            "listed address that carries a denied one",
            Kind {
                host: "2002:a00:1c::1",
                listed: &["[2002:a00:1c::1]"],
                org_denies: Some("10.0.0.0/8"),
                ..Kind::default()
            },
            false,
            "pppppppppp",
        ),
        (
            "listed unspecified IPv4 address",
            Kind {
                host: "0.0.0.0",
                listed: &["0.0.0.0"],
                org_denies: Some("10.0.0.0/8"),
                ..Kind::default()
            },
            false,
            "pppppppppp",
        ),
        (
            "listed unspecified IPv6 address",
            Kind {
                host: "::",
                listed: &["[::]"],
                org_denies: Some("10.0.0.0/8"),
                ..Kind::default()
            },
            false,
            "pppppppppp",
        ),
        (
            "listed unspecified mapped address",
            Kind {
                host: "::ffff:0:0",
                listed: &["[::ffff:0:0]"],
                org_denies: Some("10.0.0.0/8"),
                ..Kind::default()
            },
            false,
            "pppppppppp",
        ),
        (
            "listed, always ask an address",
            Kind {
                ask: &["10.0.0.28"],
                ..listed()
            },
            true,
            "aaaaaaaaaa",
        ),
        (
            "listed, denied, whitelisted",
            Kind {
                org_denies: Some("listed.test"),
                whitelisted: true,
                ..listed()
            },
            false,
            "pppppppppp",
        ),
        (
            "listed, organization lists another",
            Kind {
                org_allows: Some("other.test"),
                ..listed()
            },
            false,
            "pppppppppp",
        ),
        (
            "whitelisted",
            Kind {
                whitelisted: true,
                ..other("wl.test")
            },
            true,
            "ppppppppap",
        ),
        (
            "allow all",
            Kind {
                allow_all: true,
                ..other("plain.test")
            },
            true,
            "aaaaaappap",
        ),
        (
            "danger",
            Kind {
                danger: true,
                ..other("plain.test")
            },
            true,
            "aaaaaappap",
        ),
        ("ordinary", other("plain.test"), false, "pppppppppp"),
        (
            "organization list alone",
            Kind {
                org_allows: Some("org.test"),
                ..other("org.test")
            },
            false,
            "pppppppppp",
        ),
        (
            "organization list, whitelisted",
            Kind {
                org_allows: Some("org.test"),
                whitelisted: true,
                ..other("org.test")
            },
            true,
            "aaaaaappap",
        ),
        (
            "subdomain",
            Kind {
                listed: L,
                allow_all: true,
                ..other("sub.listed.test")
            },
            true,
            "aaaaaappap",
        ),
        (
            "subdomain, whitelisted",
            Kind {
                listed: L,
                whitelisted: true,
                ..other("sub.listed.test")
            },
            true,
            "ppppppppap",
        ),
        (
            "capitals",
            Kind {
                listed: &["Listed.test"],
                whitelisted: true,
                ..other("listed.test")
            },
            true,
            "ppppppppap",
        ),
        (
            "wildcard",
            Kind {
                listed: &["*.listed.test"],
                whitelisted: true,
                ..other("listed.test")
            },
            true,
            "ppppppppap",
        ),
        (
            "URL",
            Kind {
                listed: &["https://listed.test"],
                whitelisted: true,
                ..other("listed.test")
            },
            true,
            "ppppppppap",
        ),
        (
            "address of a listed name",
            Kind {
                listed: L,
                ..other("10.0.0.28")
            },
            false,
            "pppppppppp",
        ),
    ];
    let mut wrong = Vec::new();
    for (label, kind, by_name, expected) in &rows {
        let held = kind.held();
        assert_eq!(held.allows(kind.host, &[]), *by_name, "{label}: by name");
        let got: String = ADDRESSES
            .iter()
            .map(|a| {
                if held.allows(kind.host, &strings(a)) {
                    'a'
                } else {
                    'p'
                }
            })
            .collect();
        // A name refused by itself is refused at every address.
        assert!(*by_name || !got.contains('a'), "{label}: {got}");
        if got != *expected {
            wrong.push(format!("{label}: {got}, not {expected}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_denied_address_is_denied_in_every_form_that_carries_it() {
    let held = Kind {
        host: "listed.test",
        listed: L,
        org_denies: Some("10.0.0.0/8"),
        ..Kind::default()
    }
    .held();
    for address in [
        "::ffff:10.0.0.28",
        "64:ff9b::a00:1c",
        "2002:a00:1c::1",
        "::a00:1c",
        "::ffff:0:a00:1c",
        "64:ff9b:1::a00:1c",
        "nonsense",
        // The unspecified addresses reach this machine: an address entry holds them too.
        "0.0.0.0",
        "::",
        "::ffff:0.0.0.0",
        "64:ff9b::0.0.0.0",
        "2002::1",
        "::ffff:0:0.0.0.0",
        "64:ff9b:1::0.0.0.0",
    ] {
        assert!(
            !held.allows("listed.test", &strings(&[address])),
            "{address}"
        );
    }
    assert!(held.allows("listed.test", &strings(&["::ffff:11.0.0.1"])));
}

/// The proxy over the lists and the organization's policy: `listed.test` is in `allowHosts`, `wl.test` in the
/// whitelist.
fn rules(managed: Option<ManagedEgressPolicy>) -> Decide {
    let listed = Kind {
        host: "wl.test",
        listed: L,
        whitelisted: true,
        ..Kind::default()
    }
    .held();
    Arc::new(move |host, addresses| {
        let ctx = WhitelistContext::default();
        let lists = Lists {
            ctx: &ctx,
            managed: managed.as_ref(),
            whitelist: &listed.whitelist,
            egress: &listed.egress,
        };
        decide_for_child(host, lists, addresses)
    })
}

/// A resolver that answers `first` once and `then` from there on; counts the calls.
fn resolver(first: &'static [&str], then: &'static [&str]) -> (Resolver, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&calls);
    let resolve: Resolver = Arc::new(move |_| {
        let answer = if count.fetch_add(1, Ordering::SeqCst) == 0 {
            first
        } else {
            then
        };
        let answer = answer
            .iter()
            .map(|a| SocketAddr::new(a.parse::<IpAddr>().expect("address"), 0))
            .collect();
        Box::pin(async move { Ok(answer) })
    });
    (resolve, calls)
}

async fn start(
    resolve: Resolver,
    upstream: Option<SocketAddr>,
    managed: Option<ManagedEgressPolicy>,
) -> EgressProxy {
    let mut options = Options::new(rules(managed));
    options.resolve = resolve;
    options.upstream = upstream;
    EgressProxy::start(options, Bind::default())
        .await
        .expect("started")
}

/// The status line the proxy answers a CONNECT with.
async fn connect(proxy: &EgressProxy, host: &str, port: u16) -> String {
    status(proxy, &format!("CONNECT {host}:{port} HTTP/1.1\r\n\r\n")).await
}

/// The status line the proxy answers `head` with.
async fn status(proxy: &EgressProxy, head: &str) -> String {
    let at = SocketAddr::new(proxy.endpoint().host, proxy.endpoint().http_port);
    let mut c = TcpStream::connect(at).await.expect("proxy");
    c.write_all(head.as_bytes()).await.expect("sent");
    let mut got = [0; 12];
    c.read_exact(&mut got).await.expect("a reply");
    String::from_utf8_lossy(&got).into_owned()
}

#[tokio::test]
async fn a_tunnel_to_a_listed_name_opens_at_a_loopback_or_metadata_address() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bound");
    let port = listener.local_addr().expect("address").port();
    // The first address is dialed; the others are there to be judged.
    for answer in [
        &["127.0.0.1"][..],
        &["127.0.0.1", "10.0.0.28"],
        &["127.0.0.1", "169.254.169.254"],
    ] {
        let (resolve, calls) = resolver(answer, &["93.184.215.14"]);
        let proxy = start(resolve, None, None).await;
        assert_eq!(
            connect(&proxy, "listed.test", port).await,
            "HTTP/1.1 200",
            "{answer:?}"
        );
        // One lookup: what was judged is what is dialed, whatever a second one would say.
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let proxy = start(resolver(answer, answer).0, None, None).await;
        assert_eq!(
            connect(&proxy, "wl.test", port).await,
            "HTTP/1.1 403",
            "{answer:?}"
        );
    }
}

#[tokio::test]
async fn a_listed_name_at_a_denied_address_is_refused_and_not_dialed() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bound");
    let at = listener.local_addr().expect("address");
    let port = at.port();
    for head in [
        format!("CONNECT listed.test:{port} HTTP/1.1\r\n\r\n"),
        format!("GET http://listed.test:{port}/ HTTP/1.1\r\nHost: listed.test\r\n\r\n"),
    ] {
        // The allowed address is first: a dial would reach the listener.
        let (resolve, calls) = resolver(&["127.0.0.1", "10.0.0.28"], &["127.0.0.1"]);
        let proxy = start(resolve, None, Some(policy(None, Some("10.0.0.0/8")))).await;
        assert_eq!(status(&proxy, &head).await, "HTTP/1.1 403", "{head}");
        assert_eq!(calls.load(Ordering::SeqCst), 1, "{head}");
        let sentinel = TcpStream::connect(at).await.expect("listener");
        let (_, first) = listener.accept().await.expect("accepted");
        assert_eq!(first, sentinel.local_addr().expect("address"), "{head}");
    }
}

/// An upstream DNS server that answers every query with the metadata address.
async fn metadata_dns() -> SocketAddr {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bound");
    let at = socket.local_addr().expect("address");
    tokio::spawn(async move {
        let mut buf = [0; 512];
        while let Ok((n, from)) = socket.recv_from(&mut buf).await {
            let mut reply = buf[..n].to_vec();
            reply[2] |= 0x80;
            reply[7] = 1;
            reply.extend([0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 169, 254, 169, 254]);
            let _ = socket.send_to(&reply, from).await;
        }
    });
    at
}

#[tokio::test]
async fn a_dns_answer_for_a_listed_name_keeps_its_address_unless_it_is_denied() {
    let upstream = metadata_dns().await;
    for (managed, name, records) in [
        (None, "listed.test", 1),
        (None, "wl.test", 0),
        (Some(policy(None, Some("169.254.0.0/16"))), "listed.test", 0),
    ] {
        let proxy = start(
            resolver(&["127.0.0.1"], &["127.0.0.1"]).0,
            Some(upstream),
            managed,
        )
        .await;
        let at = SocketAddr::new(proxy.endpoint().host, proxy.endpoint().dns_port);
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("bound");
        let mut query = vec![0, 7, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        for label in name.split('.') {
            query.push(u8::try_from(label.len()).expect("short"));
            query.extend(label.bytes());
        }
        query.extend([0, 0, 1, 0, 1]);
        socket.send_to(&query, at).await.expect("sent");
        let mut reply = [0; 512];
        socket.recv(&mut reply).await.expect("a reply");
        // Answered, not refused.
        assert_eq!((reply[3] & 0x0f, reply[7]), (0, records), "{name}");
    }
}
