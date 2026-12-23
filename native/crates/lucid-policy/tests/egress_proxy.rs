// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! The egress proxy on loopback. Port of `harness/runs/egress_proxy.test.ts`, `egress_proxy_resolved.test.ts` and
//! `egress_proxy_answers.test.ts`, with the limits this side adds. The rules and the resolver are handed in; every
//! socket is on `127.0.0.1` or `::1` with a port the system gives.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lucid_policy::egress_policy::{EgressDecision, EgressVerdict, EgressVia};
use lucid_policy::egress_proxy::{
    Action, Bind, Channel, Decide, EgressProxy, Limits, Options, ProxyDecision, ProxyEvent,
    block_audit, dns, host_from_absolute_uri, judge_target, live_decide, target_host,
};
use lucid_policy::network_whitelist::WhitelistContext;
use lucid_policy::resolved::Resolver;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::time::timeout;

fn decision(verdict: EgressVerdict, question: Option<String>) -> EgressDecision {
    EgressDecision {
        verdict,
        via: EgressVia::Host,
        entry: None,
        question,
        remember: None,
        refused: None,
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the condition of a test rule"
)]
fn when(allow: bool) -> EgressVerdict {
    if allow {
        EgressVerdict::Allow
    } else {
        EgressVerdict::Prompt
    }
}

/// Allows `names` by name; when addresses are given, only when every one is `good`.
fn rules(names: &'static [&'static str], good: fn(&str) -> bool) -> Decide {
    Arc::new(move |host, addresses| {
        let allow = names.contains(&host) && addresses.iter().all(|a| good(a));
        decision(when(allow), None)
    })
}

fn only(names: &'static [&'static str]) -> Decide {
    rules(names, |_| true)
}

fn socket_addrs(list: &[&str]) -> Vec<SocketAddr> {
    list.iter()
        .map(|a| SocketAddr::new(a.parse::<IpAddr>().expect("address"), 0))
        .collect()
}

/// Answers each call with the next of `answers`, the last one from then on; counts the calls.
fn resolver(answers: &[&[&str]]) -> (Resolver, Arc<AtomicUsize>) {
    let answers: Vec<Vec<SocketAddr>> = answers.iter().map(|a| socket_addrs(a)).collect();
    let calls = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&calls);
    let resolve: Resolver = Arc::new(move |_| {
        let i = count.fetch_add(1, Ordering::SeqCst);
        let answer = answers[i.min(answers.len() - 1)].clone();
        Box::pin(async move { Ok(answer) })
    });
    (resolve, calls)
}

fn options(decide: Decide) -> Options {
    let mut options = Options::new(decide);
    // No test reaches the machine's resolver or its DNS server.
    options.resolve = resolver(&[&["127.0.0.1"]]).0;
    options.upstream = None;
    options
}

async fn start(options: Options) -> EgressProxy {
    EgressProxy::start(options, Bind::default())
        .await
        .expect("started")
}

fn http(proxy: &EgressProxy) -> SocketAddr {
    SocketAddr::new(proxy.endpoint().host, proxy.endpoint().http_port)
}

fn dns_at(proxy: &EgressProxy) -> SocketAddr {
    SocketAddr::new(proxy.endpoint().host, proxy.endpoint().dns_port)
}

fn last(proxy: &EgressProxy) -> ProxyEvent {
    proxy.events().pop().expect("an event")
}

/// Sends `send` and collects every byte until the proxy closes, for a CONNECT that succeeds with one request through
/// the tunnel.
async fn through(to: SocketAddr, send: &[u8]) -> String {
    let mut c = TcpStream::connect(to).await.expect("proxy");
    c.write_all(send).await.expect("sent");
    let mut got = Vec::new();
    let mut chunk = [0; 4096];
    let mut asked = false;
    let _ = timeout(Duration::from_secs(12), async {
        loop {
            let n = c.read(&mut chunk).await.unwrap_or(0);
            if n == 0 {
                break;
            }
            got.extend_from_slice(&chunk[..n]);
            if !asked && got.starts_with(b"HTTP/1.1 200 Connection Established") {
                asked = true;
                let _ = c.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").await;
            }
        }
    })
    .await;
    String::from_utf8_lossy(&got).into_owned()
}

/// A server that answers every request with `tag` and closes.
async fn tag_server(tag: &'static str, host: &str, port: u16) -> u16 {
    let listener = TcpListener::bind((host.parse::<IpAddr>().expect("address"), port))
        .await
        .expect("bound");
    let port = listener.local_addr().expect("address").port();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = listener.accept().await {
            let mut chunk = [0; 4096];
            if c.read(&mut chunk).await.unwrap_or(0) == 0 {
                continue;
            }
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{tag}",
                tag.len()
            );
            let _ = c.write_all(reply.as_bytes()).await;
        }
    });
    port
}

fn connect(host: &str, port: u16) -> Vec<u8> {
    format!("CONNECT {host}:{port} HTTP/1.1\r\n\r\n").into_bytes()
}

// ---- the decision ------------------------------------------------------------------------------

#[test]
fn only_an_allow_passes_and_the_reason_says_why_not() {
    let decide = only(&["pypi.org"]);
    let allowed = judge_target("PyPI.org:443", &decide, &[]);
    assert_eq!(
        (
            allowed.action,
            allowed.host.as_str(),
            allowed.reason.as_str()
        ),
        (Action::Allow, "pypi.org", "allowed")
    );
    let denied = judge_target("s0m3b64.attacker.cn", &decide, &[]);
    assert_eq!(
        (denied.action, denied.reason.as_str()),
        (Action::Deny, "prompt-not-auto-allowed")
    );
    let asks: Decide = Arc::new(|_, _| decision(EgressVerdict::Prompt, Some("why".into())));
    assert_eq!(
        judge_target("a.example", &asks, &[]).reason,
        "prompt-not-auto-allowed: why"
    );
    let refuses: Decide = Arc::new(|_, _| {
        let mut d = decision(EgressVerdict::Prompt, None);
        d.refused = Some("blocked".into());
        d
    });
    assert_eq!(
        judge_target("a.example", &refuses, &[]).reason,
        "refused: blocked"
    );
    for bad in ["", "   ", "has space", "a/b", "\0"] {
        let d = judge_target(bad, &decide, &[]);
        assert_eq!(
            (d.action, d.reason.as_str(), d.via_str()),
            (Action::Deny, "unparseable-host", "fail-closed"),
            "{bad:?}"
        );
    }
}

#[test]
fn the_name_that_is_decided_on_is_the_name_that_was_asked_for() {
    for (raw, host) in [
        ("PyPI.org:443", "pypi.org"),
        ("[2001:db8::1]:443", "2001:db8::1"),
        ("::1", "::1"),
        ("example.com.", "example.com"),
        ("Example.COM", "example.com"),
        ("127.0.0.1:80", "127.0.0.1"),
    ] {
        assert_eq!(target_host(raw).as_deref(), Some(host), "{raw}");
    }
    for raw in [
        "bad host",
        "a/b",
        "example.com#.example.de",
        "example.com?.example.de",
        "example.de@example.com",
        "0x7f.1",
        "2130706433",
        "example.com..",
        "[::1",
        "[::1]x",
        "example.com:99999",
    ] {
        assert_eq!(target_host(raw), None, "{raw}");
    }
    let long = format!("{}.example", "a".repeat(250));
    assert_eq!(target_host(&long), None);
}

/// The rules of the browser tools with an empty home: the live decision for targets that need no user files.
#[test]
fn the_live_rules_follow_the_network_target_rules() {
    let decide = live_decide(WhitelistContext::default());
    for target in [
        "2001:db8::1",
        "[::]:80",
        "[::ffff:203.0.113.9]:443",
        "203.0.113.9:443",
        "example.de.",
        "example.xn--p1ai",
        "169.254.169.254:80",
        "metadata.google.internal.",
        "[fd00:ec2::254]:80",
    ] {
        assert_eq!(
            judge_target(target, &decide, &[]).action,
            Action::Deny,
            "{target}"
        );
    }
}

#[test]
fn a_refusal_becomes_an_audit_record_and_an_allow_does_not() {
    let event = |channel, host: &str, action| ProxyEvent {
        channel,
        decision: ProxyDecision {
            action,
            host: host.to_owned(),
            reason: "prompt-not-auto-allowed".to_owned(),
            via: Some(EgressVia::AllowAll),
        },
    };
    let dns_block = block_audit(&event(Channel::Dns, "attacker.cn", Action::Deny)).expect("audit");
    assert_eq!(
        (
            dns_block.kind,
            dns_block.tool,
            dns_block.host.as_str(),
            dns_block.reason.as_str()
        ),
        (
            "dns_query_blocked",
            "subprocess-dns",
            "attacker.cn",
            "subprocess DNS to attacker.cn denied (prompt-not-auto-allowed)"
        )
    );
    let connect_block = block_audit(&event(Channel::Connect, "", Action::Deny)).expect("audit");
    assert_eq!(
        (
            connect_block.kind,
            connect_block.tool,
            connect_block.host.as_str()
        ),
        (
            "subprocess_egress_blocked",
            "subprocess-connect",
            "(unparsed)"
        )
    );
    assert_eq!(
        block_audit(&event(Channel::Dns, "pypi.org", Action::Allow)),
        None
    );
}

#[test]
fn the_host_of_an_absolute_request_line_is_read_for_the_record() {
    assert_eq!(
        host_from_absolute_uri("GET http://evil.example/path HTTP/1.1"),
        "evil.example"
    );
    assert_eq!(host_from_absolute_uri("GET /relative HTTP/1.1"), "");
    let long = format!("GET http://{}.example/ HTTP/1.1", "a".repeat(2000));
    assert_eq!(host_from_absolute_uri(&long), "");
}

// ---- CONNECT and plain HTTP --------------------------------------------------------------------

#[tokio::test]
async fn the_dialed_address_is_the_checked_one_when_the_resolver_changes_its_answer() {
    let port = tag_server("checked", "127.0.0.1", 0).await;
    tag_server("second", "::1", port).await;
    for request in [
        connect("pinned.example.com", port),
        format!("GET http://pinned.example.com:{port}/ HTTP/1.1\r\nHost: x\r\n\r\n").into_bytes(),
    ] {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&seen);
        let decide: Decide = Arc::new(move |host, addresses| {
            if !addresses.is_empty() {
                record.lock().expect("lock").push(addresses.to_vec());
            }
            let allow = host == "pinned.example.com" && addresses.iter().all(|a| a == "127.0.0.1");
            decision(when(allow), None)
        });
        let (resolve, calls) = resolver(&[&["127.0.0.1"], &["::1"]]);
        let mut o = options(decide);
        o.resolve = resolve;
        let proxy = start(o).await;
        let reply = through(http(&proxy), &request).await;
        assert!(
            reply.contains("checked") && !reply.contains("second"),
            "{reply}"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(*seen.lock().expect("lock"), [["127.0.0.1"]]);
    }
}

#[tokio::test]
async fn the_checked_addresses_are_tried_in_order() {
    let port = tag_server("second address", "127.0.0.1", 0).await;
    let mut o = options(only(&["pinned.example.com"]));
    o.resolve = resolver(&[&["::1", "127.0.0.1"]]).0;
    let proxy = start(o).await;
    let reply = through(http(&proxy), &connect("pinned.example.com", port)).await;
    assert!(reply.contains("second address"), "{reply}");
}

#[tokio::test]
async fn a_name_with_one_refused_address_is_refused_and_not_dialed() {
    let port = tag_server("dialed", "127.0.0.1", 0).await;
    let mut o = options(rules(&["pinned.example.com"], |a| a == "127.0.0.1"));
    o.resolve = resolver(&[&["127.0.0.1", "169.254.169.254"]]).0;
    let proxy = start(o).await;
    let reply = through(http(&proxy), &connect("pinned.example.com", port)).await;
    assert!(
        reply.starts_with("HTTP/1.1 403") && !reply.contains("dialed"),
        "{reply}"
    );
}

#[tokio::test]
async fn a_refusal_names_the_host_and_the_event_keeps_the_address() {
    let question = "git.corp.example is at 10.1.2.3 on your local network";
    let decide: Decide = Arc::new(move |_, addresses| {
        decision(when(addresses.is_empty()), Some(question.to_owned()))
    });
    let mut o = options(decide);
    o.resolve = resolver(&[&["10.1.2.3"]]).0;
    let proxy = start(o).await;
    let reply = through(http(&proxy), &connect("git.corp.example", 443)).await;
    assert_eq!(
        reply,
        "HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\nLUCID egress proxy: git.corp.example denied (prompt-not-auto-allowed).\r\n"
    );
    let event = last(&proxy);
    assert_eq!(event.decision.action, Action::Deny);
    assert!(event.decision.reason.contains(question));
    assert_eq!(proxy.events().len(), 1, "only the final decision is logged");
}

#[tokio::test]
async fn a_decision_that_needs_no_address_makes_no_lookup() {
    let port = tag_server("literal", "127.0.0.1", 0).await;
    let (resolve, calls) = resolver(&[&["127.0.0.1"]]);
    let mut o = options(only(&["127.0.0.1"]));
    o.resolve = resolve;
    let proxy = start(o).await;
    let reply = through(http(&proxy), &connect("127.0.0.1", port)).await;
    assert!(reply.contains("literal"), "{reply}");
    let refused = through(http(&proxy), &connect("refused.example.com", 443)).await;
    assert!(refused.starts_with("HTTP/1.1 403"), "{refused}");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_lookup_that_fails_is_refused() {
    let mut o = options(only(&["gone.example.com"]));
    o.resolve = Arc::new(|_| Box::pin(async { Err(io::ErrorKind::NotFound.into()) }));
    let proxy = start(o).await;
    let reply = through(http(&proxy), &connect("gone.example.com", 443)).await;
    assert!(reply.starts_with("HTTP/1.1 403"), "{reply}");
    let event = last(&proxy);
    assert_eq!(
        (event.decision.reason.as_str(), event.decision.via_str()),
        ("lookup-failed", "fail-closed")
    );
}

#[tokio::test]
async fn a_plain_request_is_rewritten_to_origin_form_and_the_body_streams_through() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bound");
    let port = listener.local_addr().expect("address").port();
    let (seen, got) = tokio::sync::oneshot::channel();
    let body = "x".repeat(200_000);
    let length = body.len();
    tokio::spawn(async move {
        let (mut c, _) = listener.accept().await.expect("dialed");
        let mut request = Vec::new();
        let mut chunk = [0; 8192];
        while !request.windows(4).any(|w| w == b"\r\n\r\n")
            || request.len()
                < request
                    .windows(4)
                    .position(|w| w == b"\r\n\r\n")
                    .expect("head")
                    + 4
                    + length
        {
            let n = c.read(&mut chunk).await.expect("read");
            assert!(n > 0, "cut short");
            request.extend_from_slice(&chunk[..n]);
        }
        c.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\ndata: FIRST\n\n")
            .await
            .expect("write");
        // The second part only goes out once the client has the first: a proxy that buffers would end here.
        tokio::time::sleep(Duration::from_millis(100)).await;
        c.write_all(b"data: SECOND\n\n").await.expect("write");
        let _ = seen.send(request);
    });
    let proxy = start(options(only(&["127.0.0.1"]))).await;
    let request = format!(
        "POST http://user:pw@127.0.0.1:{port}/a/../api/chat?stream=1 HTTP/1.1\r\nHost: wrong\r\nProxy-Connection: keep-alive\r\nProxy-Authorization : Basic x\r\nContent-Length: {length}\r\n\r\n{body}"
    );
    let reply = through(http(&proxy), request.as_bytes()).await;
    assert!(
        reply.contains("data: FIRST") && reply.contains("data: SECOND"),
        "{reply}"
    );
    let request = String::from_utf8(got.await.expect("seen")).expect("text");
    let (head, sent) = request.split_once("\r\n\r\n").expect("head");
    assert_eq!(
        head,
        format!(
            "POST /api/chat?stream=1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {length}\r\nConnection: close"
        )
    );
    assert_eq!(sent, body);
    let event = last(&proxy);
    assert_eq!(
        (
            event.channel,
            event.decision.action,
            event.decision.host.as_str()
        ),
        (Channel::Connect, Action::Allow, "127.0.0.1")
    );
}

#[tokio::test]
async fn anything_but_connect_and_absolute_http_is_refused_and_logged() {
    let proxy = start(options(only(&["127.0.0.1"]))).await;
    for request in [
        "GET /relative HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        "GET ftp://127.0.0.1/x HTTP/1.1\r\n\r\n",
        "BREW http://[nope HTTP/1.1\r\n\r\n",
        "CONNECT 127.0.0.1:1 SPDY/3\r\n\r\n",
    ] {
        let reply = through(http(&proxy), request.as_bytes()).await;
        assert!(
            reply.starts_with("HTTP/1.1 400 Bad Request"),
            "{request:?}: {reply}"
        );
        assert!(
            reply.contains("only CONNECT tunnels and absolute-form http:// requests are mediated")
        );
        let event = last(&proxy);
        assert_eq!(
            (event.decision.action, event.decision.reason.as_str()),
            (Action::Deny, "unsupported-request")
        );
    }
    // A head that never ends.
    let huge = format!(
        "GET http://127.0.0.1/ HTTP/1.1\r\nX-Pad: {}",
        "a".repeat(70_000)
    );
    let reply = through(http(&proxy), huge.as_bytes()).await;
    assert!(reply.starts_with("HTTP/1.1 431"), "{reply}");
    let long_line = format!("CONNECT {}:443 HTTP/1.1\r\n\r\n", "a".repeat(9000));
    let reply = through(http(&proxy), long_line.as_bytes()).await;
    assert!(reply.contains("the CONNECT line is too long"), "{reply}");
    let long_authority = format!(
        "GET http://{}@127.0.0.1/ HTTP/1.1\r\n\r\n",
        "u".repeat(1100)
    );
    let reply = through(http(&proxy), long_authority.as_bytes()).await;
    assert!(reply.starts_with("HTTP/1.1 431"), "{reply}");
}

/// A listener that counts every dial it gets.
async fn counting_listener() -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bound");
    let port = listener.local_addr().expect("address").port();
    let dials = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&dials);
    tokio::spawn(async move {
        while listener.accept().await.is_ok() {
            count.fetch_add(1, Ordering::SeqCst);
        }
    });
    (port, dials)
}

#[tokio::test]
async fn a_refused_target_is_never_dialed() {
    let (port, dials) = counting_listener().await;
    let proxy = start(options(only(&[]))).await;
    for request in [
        connect("127.0.0.1", port),
        format!("GET http://127.0.0.1:{port}/v1/models HTTP/1.1\r\n\r\n").into_bytes(),
    ] {
        let reply = through(http(&proxy), &request).await;
        assert!(
            reply.starts_with("HTTP/1.1 403 Forbidden") && reply.contains("127.0.0.1 denied"),
            "{reply}"
        );
        assert_eq!(last(&proxy).decision.host, "127.0.0.1");
    }
    // Accepts are in order: after a dial of our own is counted, an earlier one would be too.
    let _own = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .expect("dial");
    while dials.load(Ordering::SeqCst) == 0 {
        tokio::task::yield_now().await;
    }
    assert_eq!(dials.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn an_allowed_target_that_does_not_answer_gets_502() {
    let dead = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bound");
    let port = dead.local_addr().expect("address").port();
    drop(dead);
    let proxy = start(options(only(&["127.0.0.1"]))).await;
    let reply = through(
        http(&proxy),
        format!("GET http://127.0.0.1:{port}/ HTTP/1.1\r\n\r\n").as_bytes(),
    )
    .await;
    assert!(reply.starts_with("HTTP/1.1 502 Bad Gateway"), "{reply}");
}

#[tokio::test]
async fn bytes_a_client_sends_with_its_connect_reach_the_destination() {
    let port = tag_server("early", "127.0.0.1", 0).await;
    let proxy = start(options(only(&["127.0.0.1"]))).await;
    let mut request = connect("127.0.0.1", port);
    request.extend_from_slice(b"GET / HTTP/1.1\r\n\r\n");
    let mut c = TcpStream::connect(http(&proxy)).await.expect("proxy");
    c.write_all(&request).await.expect("sent");
    let mut got = String::new();
    timeout(Duration::from_secs(5), c.read_to_string(&mut got))
        .await
        .expect("in time")
        .expect("read");
    assert!(
        got.contains("200 Connection Established") && got.ends_with("early"),
        "{got}"
    );
}

// ---- limits ------------------------------------------------------------------------------------

#[tokio::test]
async fn one_connection_over_the_limit_is_answered_503() {
    let mut o = options(only(&["127.0.0.1"]));
    o.limits.connections = 2;
    let proxy = start(o).await;
    let mut held = Vec::new();
    for _ in 0..2 {
        held.push(TcpStream::connect(http(&proxy)).await.expect("proxy"));
    }
    let mut third = TcpStream::connect(http(&proxy)).await.expect("proxy");
    let mut reply = Vec::new();
    let _ = timeout(Duration::from_secs(5), third.read_to_end(&mut reply)).await;
    assert!(
        reply.starts_with(b"HTTP/1.1 503"),
        "{}",
        String::from_utf8_lossy(&reply)
    );
    // A place comes free when a connection ends.
    drop(held.pop());
    let answered = timeout(Duration::from_secs(5), async {
        loop {
            let reply = through(http(&proxy), &connect("refused.example", 1)).await;
            if reply.starts_with("HTTP/1.1 403") {
                break;
            }
        }
    })
    .await;
    assert!(answered.is_ok());
}

#[tokio::test]
async fn a_client_that_does_not_send_its_head_in_time_is_closed() {
    let mut o = options(only(&[]));
    o.limits.head = Duration::from_millis(300);
    let proxy = start(o).await;
    let mut c = TcpStream::connect(http(&proxy)).await.expect("proxy");
    c.write_all(b"CONNECT slow.example:443 HTTP/1.1\r\n")
        .await
        .expect("sent");
    let start = Instant::now();
    let mut reply = Vec::new();
    let read = timeout(Duration::from_secs(5), c.read_to_end(&mut reply)).await;
    assert!(read.is_ok(), "not closed");
    assert_eq!(reply, Vec::<u8>::new());
    assert!(start.elapsed() >= Duration::from_millis(250));
    assert_eq!(proxy.events(), Vec::new());
}

#[tokio::test]
async fn the_events_kept_are_the_newest_and_a_long_name_is_cut() {
    let seen = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&seen);
    let mut o = options(only(&[]));
    o.max_events = 2;
    o.on_event = Some(Arc::new(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
    }));
    let proxy = start(o).await;
    for host in ["a.example", "b.example"] {
        through(http(&proxy), &connect(host, 1)).await;
    }
    through(
        http(&proxy),
        format!("CONNECT {} HTTP/1.1\r\n\r\n", "x".repeat(2000)).as_bytes(),
    )
    .await;
    let hosts: Vec<String> = proxy
        .events()
        .into_iter()
        .map(|e| e.decision.host)
        .collect();
    assert_eq!(hosts, ["b.example".to_owned(), "x".repeat(253)]);
    assert_eq!(seen.load(Ordering::SeqCst), 3);
}

// ---- lifetime ----------------------------------------------------------------------------------

#[tokio::test]
async fn after_stop_or_drop_nothing_resolves_or_connects() {
    for stop in [true, false] {
        let port = tag_server("up", "127.0.0.1", 0).await;
        let proxy = start(options(only(&["127.0.0.1", "pypi.org"]))).await;
        let endpoint = proxy.endpoint().clone();
        let (http_at, dns_at) = (http(&proxy), dns_at(&proxy));
        assert_eq!(endpoint.http_proxy_url, format!("http://{http_at}"));
        let conf = std::fs::read_to_string(&endpoint.resolv_conf).expect("resolv.conf");
        assert!(conf.contains("\nnameserver 127.0.0.1\n"), "{conf}");
        // A tunnel that is open when the proxy ends is cut.
        let mut tunnel = TcpStream::connect(http_at).await.expect("proxy");
        tunnel
            .write_all(&connect("127.0.0.1", port))
            .await
            .expect("sent");
        let mut first = [0; 64];
        assert!(tunnel.read(&mut first).await.expect("read") > 0);
        if stop {
            proxy.stop().await;
        } else {
            drop(proxy);
        }
        let mut rest = Vec::new();
        let cut = timeout(Duration::from_secs(5), tunnel.read_to_end(&mut rest)).await;
        assert!(cut.is_ok(), "stop {stop}");
        assert!(!endpoint.resolv_conf.exists());
        // The ports are free again.
        timeout(Duration::from_secs(5), async {
            while TcpListener::bind(http_at).await.is_err()
                || UdpSocket::bind(dns_at).await.is_err()
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("closed");
    }
}

#[tokio::test]
async fn a_dns_port_that_is_taken_falls_back_and_a_taken_http_port_releases_everything() {
    let taken_udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bound");
    let dns_port = taken_udp.local_addr().expect("address").port();
    let bind = Bind {
        dns_port,
        ..Bind::default()
    };
    let proxy = EgressProxy::start(options(only(&[])), bind)
        .await
        .expect("started");
    assert_ne!(proxy.endpoint().dns_port, dns_port);
    proxy.stop().await;
    drop(taken_udp);

    let holder = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bound");
    let bind = Bind {
        dns_port,
        http_port: holder.local_addr().expect("address").port(),
        ..Bind::default()
    };
    assert!(EgressProxy::start(options(only(&[])), bind).await.is_err());
    UdpSocket::bind((Ipv4Addr::LOCALHOST, dns_port))
        .await
        .expect("released");
}

// ---- DNS ---------------------------------------------------------------------------------------

const PUBLIC: [u8; 4] = [93, 184, 215, 14];
const META: [u8; 4] = [169, 254, 169, 254];

fn query(name: &str, kind: u16, edns: u16) -> Vec<u8> {
    let mut q = vec![0x42, 0x42, 1, 0, 0, 1, 0, 0, 0, 0, 0, u8::from(edns > 0)];
    for label in name.split('.') {
        q.push(u8::try_from(label.len()).expect("label"));
        q.extend_from_slice(label.as_bytes());
    }
    q.push(0);
    q.extend(kind.to_be_bytes());
    q.extend([0, 1]);
    if edns > 0 {
        q.extend([0, 0, 41]);
        q.extend(edns.to_be_bytes());
        q.extend([0; 6]);
    }
    q
}

/// A record of the question's name.
fn rr(kind: u16, data: &[u8]) -> Vec<u8> {
    let mut r = vec![0xc0, 12];
    r.extend(kind.to_be_bytes());
    r.extend([0, 1, 0, 0, 0, 60]);
    r.extend(u16::try_from(data.len()).expect("length").to_be_bytes());
    r.extend_from_slice(data);
    r
}

/// The answer to `q` with `records`.
fn answer_to(q: &[u8], records: &[Vec<u8>]) -> Vec<u8> {
    let end = 12 + q[12..].iter().position(|&b| b == 0).expect("name") + 5;
    let mut a = vec![q[0], q[1], 0x81, 0x80, 0, 1];
    a.extend(u16::try_from(records.len()).expect("count").to_be_bytes());
    a.extend([0; 4]);
    a.extend_from_slice(&q[12..end]);
    for r in records {
        a.extend_from_slice(r);
    }
    a
}

/// An upstream that answers every query with what `reply` makes of it; counts the queries.
async fn upstream(
    reply: impl Fn(&[u8]) -> Vec<Vec<u8>> + Send + 'static,
) -> (SocketAddr, Arc<AtomicUsize>) {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bound");
    let at = socket.local_addr().expect("address");
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    tokio::spawn(async move {
        let mut buf = [0; 4096];
        while let Ok((n, from)) = socket.recv_from(&mut buf).await {
            count.fetch_add(1, Ordering::SeqCst);
            for datagram in reply(&buf[..n]) {
                let _ = socket.send_to(&datagram, from).await;
            }
        }
    });
    (at, asked)
}

fn answering(records: Vec<Vec<u8>>) -> impl Fn(&[u8]) -> Vec<Vec<u8>> + Send + 'static {
    move |q| vec![answer_to(q, &records)]
}

async fn ask(to: SocketAddr, q: &[u8]) -> Vec<u8> {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bound");
    socket.send_to(q, to).await.expect("sent");
    let mut buf = vec![0; 65535];
    let n = timeout(Duration::from_secs(8), socket.recv(&mut buf))
        .await
        .expect("a reply")
        .expect("read");
    buf.truncate(n);
    buf
}

async fn dns_proxy(decide: Decide, upstream: SocketAddr) -> EgressProxy {
    let mut o = options(decide);
    o.upstream = Some(upstream);
    start(o).await
}

fn rcode(reply: &[u8]) -> u8 {
    reply[3] & 15
}

fn answers(reply: &[u8]) -> u16 {
    u16::from_be_bytes([reply[6], reply[7]])
}

fn holds(reply: &[u8], bytes: &[u8]) -> bool {
    reply.windows(bytes.len()).any(|w| w == bytes)
}

#[tokio::test]
async fn a_refused_query_gets_refused_and_the_upstream_is_never_asked() {
    let (at, asked) = upstream(answering(vec![rr(1, &PUBLIC)])).await;
    let proxy = dns_proxy(only(&[]), at).await;
    let q = query("secret.attacker.cn", 1, 0);
    let reply = ask(dns_at(&proxy), &q).await;
    assert_eq!(
        (rcode(&reply), answers(&reply), &reply[..2]),
        (5, 0, &q[..2])
    );
    assert!(reply[2] & 0x80 != 0);
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    let event = last(&proxy);
    assert_eq!(
        (event.channel, event.decision.action),
        (Channel::Dns, Action::Deny)
    );
    // A packet that is not a query.
    let reply = ask(dns_at(&proxy), &[1, 2, 3]).await;
    assert_eq!(
        last(&proxy).decision.reason,
        "unparseable-host",
        "{reply:?}"
    );
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    // One label with a dot in it does not read as the two labels of an allowed name.
    let proxy = dns_proxy(only(&["example.com"]), at).await;
    let mut dotted = query("example-com", 1, 0);
    dotted[20] = b'.';
    assert_eq!(rcode(&ask(dns_at(&proxy), &dotted).await), 5);
    assert_eq!(last(&proxy).decision.reason, "unparseable-host");
    assert_eq!(asked.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_allowed_query_goes_up_rebuilt_and_its_answer_comes_back_as_written() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let keep = Arc::clone(&sent);
    let (at, _) = upstream(move |q| {
        keep.lock().expect("lock").push(q.to_vec());
        vec![answer_to(q, &[rr(1, &PUBLIC)])]
    })
    .await;
    let proxy = dns_proxy(only(&["pypi.org"]), at).await;
    // Bytes after the question do not go upstream.
    let mut q = query("PyPI.org", 1, 0);
    let plain = query("pypi.org", 1, 0);
    q.extend_from_slice(b"smuggled");
    let reply = ask(dns_at(&proxy), &q).await;
    assert_eq!(reply, answer_to(&plain, &[rr(1, &PUBLIC)]));
    assert_eq!(*sent.lock().expect("lock"), [plain]);
    assert_eq!(last(&proxy).decision.action, Action::Allow);
}

#[tokio::test]
async fn a_dns_answer_leaves_out_the_addresses_that_would_be_refused() {
    let (at, _) = upstream(answering(vec![rr(1, &PUBLIC), rr(1, &META)])).await;
    let proxy = dns_proxy(rules(&["example.com"], |a| !a.starts_with("169.254.")), at).await;
    let reply = ask(dns_at(&proxy), &query("example.com", 1, 0)).await;
    assert_eq!(
        (
            answers(&reply),
            holds(&reply, &PUBLIC),
            holds(&reply, &META)
        ),
        (1, true, false)
    );
}

#[tokio::test]
async fn svcb_https_and_every_type_questions_are_answered_empty_without_asking() {
    let (at, asked) = upstream(answering(vec![rr(1, &PUBLIC)])).await;
    for decide in [only(&["example.com"]), only(&[])] {
        let proxy = dns_proxy(decide, at).await;
        for kind in [64, 65, 255] {
            let q = query("example.com", kind, 0);
            let reply = ask(dns_at(&proxy), &q).await;
            assert_eq!(
                (rcode(&reply), answers(&reply), reply.len()),
                (0, 0, q.len()),
                "{kind}"
            );
        }
    }
    assert_eq!(asked.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_https_record_inside_an_answer_is_left_out() {
    let hint = [0, 1, 0, 0, 4, 0, 4, 10, 1, 2, 3];
    let (at, _) = upstream(answering(vec![rr(1, &PUBLIC), rr(65, &hint)])).await;
    let proxy = dns_proxy(only(&["example.com"]), at).await;
    let reply = ask(dns_at(&proxy), &query("example.com", 1, 0)).await;
    assert_eq!((answers(&reply), holds(&reply, &[10, 1, 2, 3])), (1, false));
}

fn many(n: u8) -> Vec<Vec<u8>> {
    (1..=n).map(|i| rr(1, &[93, 184, 215, i])).collect()
}

#[tokio::test]
async fn a_rewritten_answer_fits_the_size_the_client_offered_and_says_when_it_was_cut() {
    let (at, _) = upstream(answering(many(61))).await;
    let proxy = dns_proxy(rules(&["example.com"], |a| a != "93.184.215.61"), at).await;
    for (edns, cut) in [(0, true), (100, true), (4096, false)] {
        let reply = ask(dns_at(&proxy), &query("example.com", 1, edns)).await;
        assert_eq!(reply[2] & 2 != 0, cut, "{edns}");
        assert!(answers(&reply) > 20);
        if cut {
            assert!(reply.len() <= 512 && reply.len() > 480, "{}", reply.len());
        } else {
            assert_eq!(answers(&reply), 60);
        }
    }
}

#[tokio::test]
async fn an_answer_with_nothing_left_out_is_relayed_as_the_resolver_wrote_it() {
    let target = b"\x01a\x01b\x07example\x03net\0";
    let (at, _) = upstream(move |q| {
        // A CNAME whose data the A records point into.
        let data_at = u8::try_from(q.len() + 12).expect("small");
        let mut records = vec![rr(5, target)];
        for i in 1..=25 {
            let mut r = rr(1, &[93, 184, 215, i]);
            r[1] = data_at;
            records.push(r);
        }
        vec![answer_to(q, &records)]
    })
    .await;
    let proxy = dns_proxy(only(&["example.com"]), at).await;
    let reply = ask(dns_at(&proxy), &query("example.com", 1, 0)).await;
    assert_eq!(
        (answers(&reply), reply[2] & 2, reply.len()),
        (26, 0, 12 + 17 + 29 + 400)
    );
}

#[tokio::test]
async fn an_answer_with_another_id_or_question_is_not_taken() {
    let (at, _) = upstream(|q| {
        let mut other_id = answer_to(q, &[rr(1, &[6, 6, 6, 6])]);
        other_id[0] ^= 0xff;
        let mut other_name = answer_to(q, &[rr(1, &[7, 7, 7, 7])]);
        other_name[13] = b'x';
        let mut a_query = answer_to(q, &[rr(1, &[8, 8, 8, 8])]);
        a_query[2] &= 0x7f;
        vec![
            other_id,
            other_name,
            a_query,
            answer_to(q, &[rr(1, &PUBLIC)]),
        ]
    })
    .await;
    let proxy = dns_proxy(only(&["example.com"]), at).await;
    let reply = ask(dns_at(&proxy), &query("example.com", 1, 0)).await;
    assert!(holds(&reply, &PUBLIC), "{reply:?}");
}

#[tokio::test]
async fn an_upstream_that_is_silent_missing_or_unreadable_means_refused() {
    let silent = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bound");
    let mut o = options(only(&["example.com"]));
    o.upstream = Some(silent.local_addr().expect("address"));
    o.limits.upstream = Duration::from_millis(300);
    let proxy = start(o).await;
    let reply = ask(dns_at(&proxy), &query("example.com", 1, 0)).await;
    assert_eq!(rcode(&reply), 5);
    let proxy = start(options(only(&["example.com"]))).await;
    assert_eq!(
        rcode(&ask(dns_at(&proxy), &query("example.com", 1, 0)).await),
        5
    );
    // An answer whose records are cut short.
    let (at, _) = upstream(|q| {
        let mut a = answer_to(q, &[rr(1, &PUBLIC)]);
        a.truncate(a.len() - 2);
        vec![a]
    })
    .await;
    let proxy = dns_proxy(only(&["example.com"]), at).await;
    assert_eq!(
        rcode(&ask(dns_at(&proxy), &query("example.com", 1, 0)).await),
        5
    );
}

#[tokio::test]
async fn one_query_over_the_limit_is_refused() {
    let silent = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bound");
    let mut o = options(only(&["example.com"]));
    o.upstream = Some(silent.local_addr().expect("address"));
    o.limits = Limits {
        queries: 1,
        upstream: Duration::from_secs(3),
        ..o.limits
    };
    let proxy = start(o).await;
    let first = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bound");
    let q = query("example.com", 1, 0);
    first.send_to(&q, dns_at(&proxy)).await.expect("sent");
    let mut seen = [0; 512];
    silent.recv(&mut seen).await.expect("on its way");
    let start = Instant::now();
    assert_eq!(rcode(&ask(dns_at(&proxy), &q).await), 5);
    assert!(start.elapsed() < Duration::from_secs(2));
}

/// Damaged packets and answers: nothing panics, and a rewritten answer stays within its size.
#[test]
fn damaged_messages_are_read_without_a_panic() {
    let q = query("example.com", 1, 1232);
    let records = vec![
        rr(5, b"\x01a\xc0\x0c"),
        rr(
            6,
            b"\xc0\x0c\xc0\x0c\0\0\0\x01\0\0\0\x02\0\0\0\x03\0\0\0\x04\0\0\0\x05",
        ),
        rr(15, b"\0\x0a\xc0\x0c"),
        rr(1, &PUBLIC),
        rr(28, &[0x20; 16]),
        rr(65, &[0, 1, 0]),
    ];
    let a = answer_to(&q, &records);
    let mut seed: u64 = 7;
    let mut next = |bound: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        usize::try_from(seed >> 33).expect("31 bits") % bound
    };
    for _ in 0..50_000 {
        for base in [&q, &a] {
            let mut packet = base.clone();
            for _ in 0..=next(4) {
                let i = next(packet.len());
                packet[i] = u8::try_from(next(256)).expect("a byte");
            }
            packet.truncate(next(packet.len() + 1));
            let _ = dns::parse_query(&packet);
            let _ = dns::question_name(&packet);
            let _ = dns::refusal(&packet);
            let _ = dns::answers_query(&packet, &q);
            if let Some(out) = dns::filter_answer(&packet, &mut |ip| ip.is_ipv4(), 512) {
                assert!(out.len() <= 512.max(packet.len()), "{}", out.len());
            }
        }
    }
    // A name that grows past 255 bytes through pointers.
    let mut long = answer_to(&q, &[]);
    long[7] = 2;
    let first = u8::try_from(long.len() + 12).expect("small");
    let mut data = vec![];
    for _ in 0..3 {
        data.push(60);
        data.extend([b'a'; 60]);
    }
    data.extend([0xc0, 12]);
    long.extend([
        0xc0,
        12,
        0,
        16,
        0,
        1,
        0,
        0,
        0,
        0,
        0,
        u8::try_from(data.len()).expect("small"),
    ]);
    long.extend(&data);
    let mut owner = vec![60];
    owner.extend([b'b'; 60]);
    owner.extend([60]);
    owner.extend([b'c'; 60]);
    owner.extend([0xc0, first]);
    long.extend(&owner);
    long.extend([0, 1, 0, 1, 0, 0, 0, 0, 0, 4, 1, 2, 3, 4]);
    assert_eq!(dns::filter_answer(&long, &mut |_| true, 4096), None);
    // A name that points at itself.
    let mut looped = answer_to(&q, &[]);
    looped[7] = 1;
    let at = u8::try_from(looped.len()).expect("small");
    looped.extend([0xc0, at, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0]);
    assert_eq!(dns::filter_answer(&looped, &mut |_| true, 512), None);
}
