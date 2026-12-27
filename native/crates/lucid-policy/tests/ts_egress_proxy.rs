// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `harness/runs/egress_proxy.test.ts` as it is on this branch, one test per TypeScript test, in its order.
//! Every socket is on `127.0.0.1` with a port the system gives, so the file runs under `unshare -rn` with `lo` up.
//! Where this side refuses more than the TypeScript, the test says so; `tests/egress_proxy.rs` holds those rules.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lucid_policy::egress_policy::{EgressDecision, EgressVerdict, EgressVia};
use lucid_policy::egress_proxy::{
    Action, Bind, BlockAudit, Channel, Decide, EgressProxy, Options, ProxyDecision, ProxyEvent,
    block_audit, dns, ensure_egress_proxy, host_from_absolute_uri, judge_target, live_decide,
    running_egress_proxy_url, stop_egress_proxy, target_host,
};
use lucid_policy::network_whitelist::WhitelistContext;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::time::timeout;

const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;

/// `allowOnly`: an allow for the listed hosts, a question for every other one.
fn allow_only(hosts: &'static [&'static str]) -> Decide {
    Arc::new(move |host, _| EgressDecision {
        verdict: if hosts.contains(&host) {
            EgressVerdict::Allow
        } else {
            EgressVerdict::Prompt
        },
        via: EgressVia::Host,
        entry: None,
        question: None,
        remember: None,
        refused: None,
    })
}

/// A decision that fails, as the `boom` of the TypeScript throws.
fn boom() -> Decide {
    Arc::new(|_, _| panic!("brain down"))
}

/// No test reaches the machine's resolver or its DNS server.
fn options(decide: Decide) -> Options {
    let mut options = Options::new(decide);
    options.resolve = Arc::new(|_| Box::pin(async { Ok(vec![SocketAddr::new(LOCAL.into(), 0)]) }));
    options.upstream = None;
    options
}

async fn start(options: Options) -> EgressProxy {
    EgressProxy::start(options, Bind::default())
        .await
        .expect("started")
}

fn last(proxy: &EgressProxy) -> ProxyEvent {
    proxy.events().pop().expect("an event")
}

/// `dnsQuery`: an A query for `name`, recursion wanted, one question.
fn dns_query(name: &str, id: u16) -> Vec<u8> {
    let mut q = id.to_be_bytes().to_vec();
    q.extend([1, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.split('.').filter(|l| !l.is_empty()) {
        q.push(u8::try_from(label.len()).expect("a label"));
        q.extend_from_slice(label.as_bytes());
    }
    q.extend([0, 0, 1, 0, 1]);
    q
}

/// `udpRoundTrip`: one datagram, and the first reply within `wait`.
async fn udp_round_trip(port: u16, msg: &[u8], wait: Duration) -> Option<Vec<u8>> {
    let socket = UdpSocket::bind((LOCAL, 0)).await.expect("bound");
    socket.connect((LOCAL, port)).await.expect("connected");
    socket.send(msg).await.ok()?;
    let mut buf = vec![0; 4096];
    let n = timeout(wait, socket.recv(&mut buf)).await.ok()?.ok()?;
    buf.truncate(n);
    Some(buf)
}

/// A DNS server that counts its queries and answers each with what `reply` makes of it.
async fn upstream(
    reply: impl Fn(&[u8]) -> Option<Vec<u8>> + Send + 'static,
) -> (SocketAddr, Arc<AtomicUsize>) {
    let socket = UdpSocket::bind((LOCAL, 0)).await.expect("bound");
    let at = socket.local_addr().expect("address");
    let hits = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&hits);
    tokio::spawn(async move {
        let mut buf = [0; 4096];
        while let Ok((n, from)) = socket.recv_from(&mut buf).await {
            count.fetch_add(1, Ordering::SeqCst);
            if let Some(answer) = reply(&buf[..n]) {
                let _ = socket.send_to(&answer, from).await;
            }
        }
    });
    (at, hits)
}

/// `exchange`: writes `send` and collects every byte until the proxy closes; `on_data` sees what came so far.
async fn exchange(port: u16, send: &[u8], mut on_data: impl FnMut(&[u8])) -> String {
    let mut c = TcpStream::connect((LOCAL, port)).await.expect("proxy");
    // A proxy that refuses before the whole request is written may close first.
    let _ = c.write_all(send).await;
    let mut got = Vec::new();
    let mut chunk = [0; 8192];
    let _ = timeout(Duration::from_secs(15), async {
        while let Ok(n) = c.read(&mut chunk).await {
            if n == 0 {
                break;
            }
            got.extend_from_slice(&chunk[..n]);
            on_data(&got);
        }
    })
    .await;
    String::from_utf8_lossy(&got).into_owned()
}

/// `countingListener`: a listener that counts every dial it gets.
async fn counting_listener() -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind((LOCAL, 0)).await.expect("bound");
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

/// Reads one request: its head, and its body when the head gives a length.
async fn read_request(c: &mut TcpStream) -> (String, Vec<u8>) {
    let mut request = Vec::new();
    let mut chunk = vec![0; 16384];
    loop {
        let head_end = request.windows(4).position(|w| w == b"\r\n\r\n");
        if let Some(end) = head_end {
            let head = String::from_utf8_lossy(&request[..end]).into_owned();
            let length = head
                .lines()
                .find_map(|l| l.strip_prefix("Content-Length: "))
                .map_or(0, |n| n.parse::<usize>().expect("a length"));
            if request.len() >= end + 4 + length {
                return (head, request[end + 4..].to_vec());
            }
        }
        let n = c.read(&mut chunk).await.expect("read");
        assert!(n > 0, "the request was cut short");
        request.extend_from_slice(&chunk[..n]);
    }
}

// ---- the decision ------------------------------------------------------------------------------

#[test]
fn only_an_explicit_allow_verdict_passes_a_prompt_verdict_denies() {
    let decide = allow_only(&["pypi.org"]);
    assert_eq!(judge_target("pypi.org", &decide, &[]).action, Action::Allow);
    let d = judge_target("s0m3b64.attacker.cn", &decide, &[]);
    assert_eq!(
        (d.action, d.reason.as_str()),
        (Action::Deny, "prompt-not-auto-allowed")
    );
}

#[test]
fn an_unparseable_host_is_denied() {
    for bad in ["", "   ", "has space", "a/b", "\0"] {
        let d = judge_target(bad, &allow_only(&[]), &[]);
        assert_eq!(
            (d.action, d.reason.as_str()),
            (Action::Deny, "unparseable-host"),
            "{bad:?}"
        );
    }
}

#[test]
fn a_decision_that_throws_is_denied() {
    let d = judge_target("pypi.org", &boom(), &[]);
    assert_eq!(
        (d.action, d.reason.as_str(), d.via_str()),
        (Action::Deny, "decision-error", "fail-closed")
    );
}

#[test]
fn host_is_normalized_before_deciding() {
    for (raw, host) in [
        ("PyPI.org:443", Some("pypi.org")),
        ("[2001:db8::1]:443", Some("2001:db8::1")),
        ("example.com.", Some("example.com")),
        ("Example.COM", Some("example.com")),
        ("bad host", None),
        ("a/b", None),
    ] {
        assert_eq!(target_host(raw).as_deref(), host, "{raw}");
    }
    // The decision sees the normalized host, so a list keyed on the bare host matches a host:port target.
    let d = judge_target("pypi.org:443", &allow_only(&["pypi.org"]), &[]);
    assert_eq!(d.action, Action::Allow);
}

#[test]
fn default_decide_reuses_the_real_egress_brain_and_always_returns_a_well_formed_verdict() {
    let d = judge_target("localhost", &live_decide(WhitelistContext::default()), &[]);
    assert!(matches!(d.action, Action::Allow | Action::Deny));
    assert_eq!(d.host, "localhost");
}

// ---- DNS wire format ---------------------------------------------------------------------------

#[test]
fn parse_dns_question_reads_the_qname_malformed_or_truncated_is_refused() {
    let name = |packet: &[u8]| dns::parse_query(packet).map(|q| q.name);
    assert_eq!(
        name(&dns_query("example.com", 0x1234)).as_deref(),
        Some("example.com")
    );
    assert_eq!(
        name(&dns_query("a.b.c.pypi.org", 0x1234)).as_deref(),
        Some("a.b.c.pypi.org")
    );
    assert_eq!(name(&[0; 5]), None);
    // A compression pointer in the name of a query.
    assert_eq!(
        name(&[0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0xc0, 0x0c]),
        None
    );
}

#[test]
fn build_refusal_echoes_the_header_and_question_with_qr_1_rcode_5_zero_answers() {
    let r = dns::refusal(&dns_query("attacker.cn", 0xbeef));
    assert_eq!((r[0], r[1]), (0xbe, 0xef));
    assert_ne!(r[2] & 0x80, 0);
    assert_eq!(r[3] & 0x0f, 5);
    assert_eq!((r[6], r[7]), (0, 0));
}

#[test]
fn host_from_absolute_uri_pulls_the_host_from_a_proxied_absolute_uri_request_line() {
    assert_eq!(
        host_from_absolute_uri("GET http://evil.example/path HTTP/1.1"),
        "evil.example"
    );
    assert_eq!(host_from_absolute_uri("GET /relative HTTP/1.1"), "");
}

// ---- audit fields ------------------------------------------------------------------------------

#[test]
fn egress_block_audit_maps_a_deny_to_audit_fields_per_channel_an_allow_to_none() {
    let event = |channel, action, host: &str, reason: &str, via| ProxyEvent {
        channel,
        decision: ProxyDecision {
            action,
            host: host.to_owned(),
            reason: reason.to_owned(),
            via: Some(via),
        },
    };
    let deny = |channel, host| {
        event(
            channel,
            Action::Deny,
            host,
            "prompt-not-auto-allowed",
            EgressVia::AllowAll,
        )
    };
    assert_eq!(
        block_audit(&deny(Channel::Dns, "attacker.cn")),
        Some(BlockAudit {
            kind: "dns_query_blocked",
            tool: "subprocess-dns",
            channel: Channel::Dns,
            host: "attacker.cn".to_owned(),
            reason: "subprocess DNS to attacker.cn denied (prompt-not-auto-allowed)".to_owned(),
        })
    );
    let con = block_audit(&deny(Channel::Connect, "evil.example")).expect("an audit record");
    assert_eq!(
        (con.kind, con.tool),
        ("subprocess_egress_blocked", "subprocess-connect")
    );
    let allowed = event(
        Channel::Dns,
        Action::Allow,
        "pypi.org",
        "allowed",
        EgressVia::Whitelist,
    );
    assert_eq!(block_audit(&allowed), None);
}

// ---- the live proxy on loopback ----------------------------------------------------------------

#[tokio::test]
async fn dns_a_denied_query_gets_refused_and_the_upstream_is_never_contacted() {
    let (at, hits) = upstream(|_| None).await;
    let mut o = options(allow_only(&[]));
    o.upstream = Some(at);
    let proxy = start(o).await;
    let query = dns_query("secret.attacker.cn", 0x1234);
    let reply = udp_round_trip(proxy.endpoint().dns_port, &query, Duration::from_secs(2))
        .await
        .expect("a reply");
    assert_eq!(reply[3] & 0x0f, 5);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    assert_eq!(last(&proxy).decision.action, Action::Deny);
}

/// The TypeScript relays whatever the upstream sends. Here the answer has to be one to the query that was sent (its
/// id and question); such an answer, with nothing to leave out, comes back as the upstream wrote it.
#[tokio::test]
async fn dns_an_allowed_query_is_forwarded_to_the_upstream_and_the_answer_relayed_back_verbatim() {
    let answer = |q: &[u8]| {
        let mut a = q.to_vec();
        (a[2], a[3], a[7]) = (0x81, 0x80, 1);
        // One A record for the question's name.
        a.extend([0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 93, 184, 215, 14]);
        a
    };
    let (at, hits) = upstream(move |q| Some(answer(q))).await;
    let mut o = options(allow_only(&["pypi.org"]));
    o.upstream = Some(at);
    let proxy = start(o).await;
    let query = dns_query("pypi.org", 0x1234);
    let reply = udp_round_trip(proxy.endpoint().dns_port, &query, Duration::from_secs(8)).await;
    assert_eq!(reply, Some(answer(&query)));
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert_eq!(last(&proxy).decision.action, Action::Allow);
}

#[tokio::test]
async fn connect_a_denied_target_is_refused_with_403_no_tunnel_opened() {
    let proxy = start(options(allow_only(&[]))).await;
    let reply = exchange(
        proxy.endpoint().http_port,
        b"CONNECT evil.cn:443 HTTP/1.1\r\n\r\n",
        |_| {},
    )
    .await;
    assert!(reply.contains("403 Forbidden"), "{reply}");
    assert_eq!(last(&proxy).decision.action, Action::Deny);
}

#[tokio::test]
async fn http_forward_origin_form_or_any_non_http_absolute_form_is_refused_400_and_logged_as_a_deny()
 {
    let proxy = start(options(allow_only(&["127.0.0.1"]))).await;
    let port = proxy.endpoint().http_port;
    for request in [
        "GET /relative HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        "GET ftp://127.0.0.1/x HTTP/1.1\r\n\r\n",
        "BREW http://[nope HTTP/1.1\r\n\r\n",
    ] {
        let reply = exchange(port, request.as_bytes(), |_| {}).await;
        assert!(
            reply.starts_with("HTTP/1.1 400 Bad Request"),
            "{request:?}: {reply}"
        );
        assert!(
            reply.contains("only CONNECT tunnels and absolute-form http:// requests are mediated"),
            "{reply}"
        );
        let event = last(&proxy);
        assert_eq!(
            (
                event.channel,
                event.decision.action,
                event.decision.reason.as_str()
            ),
            (Channel::Connect, Action::Deny, "unsupported-request")
        );
    }
    // A head that never ends.
    let huge = format!(
        "GET http://127.0.0.1/ HTTP/1.1\r\nX-Pad: {}",
        "a".repeat(70_000)
    );
    let reply = exchange(port, huge.as_bytes(), |_| {}).await;
    assert!(reply.starts_with("HTTP/1.1 431"), "{reply}");
}

#[tokio::test]
async fn http_forward_a_denied_or_undecidable_absolute_form_target_gets_the_connect_403_and_is_never_dialed()
 {
    let (dest, dials) = counting_listener().await;
    for decide in [allow_only(&[]), boom()] {
        let proxy = start(options(decide)).await;
        let request =
            format!("GET http://127.0.0.1:{dest}/v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        let reply = exchange(proxy.endpoint().http_port, request.as_bytes(), |_| {}).await;
        assert!(reply.starts_with("HTTP/1.1 403 Forbidden"), "{reply}");
        assert!(reply.contains("127.0.0.1 denied"), "{reply}");
        let event = last(&proxy);
        assert_eq!(
            (
                event.channel,
                event.decision.action,
                event.decision.host.as_str()
            ),
            (Channel::Connect, Action::Deny, "127.0.0.1")
        );
        proxy.stop().await;
    }
    // Accepts are in order: once a dial of our own is counted, an earlier one of the proxy would be too.
    let _own = TcpStream::connect((LOCAL, dest)).await.expect("dial");
    while dials.load(Ordering::SeqCst) == 0 {
        tokio::task::yield_now().await;
    }
    assert_eq!(dials.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn http_forward_an_allowed_absolute_form_get_streams_a_chunked_response_end_to_end_unbuffered()
 {
    let listener = TcpListener::bind((LOCAL, 0)).await.expect("bound");
    let port = listener.local_addr().expect("address").port();
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let seen = Arc::new(Mutex::new(String::new()));
    let keep = Arc::clone(&seen);
    tokio::spawn(async move {
        let (mut c, _) = listener.accept().await.expect("dialed");
        let (head, _) = read_request(&mut c).await;
        *keep.lock().expect("lock") = head;
        let first = "data: FIRST\n\n";
        let start = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{first}\r\n",
            first.len()
        );
        c.write_all(start.as_bytes()).await.expect("write");
        // SECOND goes out only after FIRST reached the client: a proxy that buffers would wait here for ever.
        let _ = released.await;
        let second = "data: SECOND\n\n";
        let end = format!("{:x}\r\n{second}\r\n0\r\n\r\n", second.len());
        c.write_all(end.as_bytes()).await.expect("write");
    });
    let proxy = start(options(allow_only(&["127.0.0.1"]))).await;
    let request = format!(
        "GET http://127.0.0.1:{port}/api/chat?stream=1 HTTP/1.1\r\nHost: wrong\r\nProxy-Connection: keep-alive\r\n\r\n"
    );
    let mut release = Some(release);
    let reply = exchange(proxy.endpoint().http_port, request.as_bytes(), |so_far| {
        if so_far.windows(11).any(|w| w == b"data: FIRST")
            && let Some(release) = release.take()
        {
            let _ = release.send(());
        }
    })
    .await;
    assert!(reply.starts_with("HTTP/1.1 200 OK"), "{reply}");
    assert!(
        reply.to_lowercase().contains("transfer-encoding: chunked"),
        "{reply}"
    );
    assert!(
        reply.contains("data: FIRST") && reply.contains("data: SECOND"),
        "{reply}"
    );
    // Origin form, the host of the URI, one request per connection, and no header of the hop to the proxy.
    assert_eq!(
        *seen.lock().expect("lock"),
        format!("GET /api/chat?stream=1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close")
    );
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
async fn http_forward_an_allowed_post_body_reaches_the_upstream_intact() {
    let body = format!(
        r#"{{"model":"llama3","messages":[{{"role":"user","content":"{}"}}]}}"#,
        "x".repeat(200_000)
    );
    let listener = TcpListener::bind((LOCAL, 0)).await.expect("bound");
    let port = listener.local_addr().expect("address").port();
    let (got, received) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (mut c, _) = listener.accept().await.expect("dialed");
        let (_, sent) = read_request(&mut c).await;
        let text = format!("len={}", sent.len());
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
            text.len()
        );
        c.write_all(reply.as_bytes()).await.expect("write");
        let _ = got.send(sent);
    });
    let proxy = start(options(allow_only(&["127.0.0.1"]))).await;
    let request = format!(
        "POST http://127.0.0.1:{port}/api/chat HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let reply = exchange(proxy.endpoint().http_port, request.as_bytes(), |_| {}).await;
    assert!(reply.contains(&format!("len={}", body.len())), "{reply}");
    assert_eq!(received.await.expect("the body"), body.as_bytes());
}

#[tokio::test]
async fn http_forward_an_allowed_target_that_refuses_the_dial_gets_502_never_a_silent_pass() {
    let dead = TcpListener::bind((LOCAL, 0)).await.expect("bound");
    let dead_port = dead.local_addr().expect("address").port();
    drop(dead);
    let proxy = start(options(allow_only(&["127.0.0.1"]))).await;
    let request = format!("GET http://127.0.0.1:{dead_port}/ HTTP/1.1\r\n\r\n");
    let reply = exchange(proxy.endpoint().http_port, request.as_bytes(), |_| {}).await;
    assert!(reply.starts_with("HTTP/1.1 502 Bad Gateway"), "{reply}");
}

#[tokio::test]
async fn connect_an_allowed_target_tunnels_through_to_the_destination() {
    let dest = TcpListener::bind((LOCAL, 0)).await.expect("bound");
    let dest_port = dest.local_addr().expect("address").port();
    tokio::spawn(async move {
        let (mut c, _) = dest.accept().await.expect("dialed");
        c.write_all(b"UPSTREAM_HELLO").await.expect("write");
    });
    let proxy = start(options(allow_only(&["127.0.0.1"]))).await;
    let request = format!("CONNECT 127.0.0.1:{dest_port} HTTP/1.1\r\n\r\n");
    let got = exchange(proxy.endpoint().http_port, request.as_bytes(), |_| {}).await;
    assert!(got.contains("200 Connection Established"), "{got}");
    assert!(got.contains("UPSTREAM_HELLO"), "{got}");
}

#[tokio::test]
async fn kill_the_proxy_after_stop_the_endpoint_is_gone_and_nothing_resolves_or_connects() {
    let proxy = start(options(allow_only(&["pypi.org"]))).await;
    let endpoint = proxy.endpoint().clone();
    assert!(proxy.running());
    proxy.stop().await;
    assert!(!endpoint.resolv_conf.exists());
    let wait = Duration::from_millis(400);
    let query = dns_query("pypi.org", 0x1234);
    assert_eq!(udp_round_trip(endpoint.dns_port, &query, wait).await, None);
    // CONNECT and plain HTTP end with it: nothing listens.
    assert!(
        TcpStream::connect((LOCAL, endpoint.http_port))
            .await
            .is_err()
    );
}

// ---- the proxy of the process ------------------------------------------------------------------

/// The tests below share the one proxy of this process: one at a time.
static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test]
async fn the_shared_singleton_starts_once_and_exposes_a_loopback_endpoint_stop_clears_it() {
    let _one = ONE.lock().await;
    let ep1 = ensure_egress_proxy(options(allow_only(&[])), Bind::default())
        .await
        .expect("started");
    let ep2 = ensure_egress_proxy(options(allow_only(&[])), Bind::default()).await;
    assert_eq!(ep2.as_ref(), Some(&ep1));
    assert_eq!(ep1.host, LOCAL);
    assert_eq!(
        ep1.http_proxy_url,
        format!("http://127.0.0.1:{}", ep1.http_port)
    );
    assert_eq!(
        running_egress_proxy_url().await,
        Some(ep1.http_proxy_url.clone())
    );
    stop_egress_proxy().await;
    assert_eq!(running_egress_proxy_url().await, None);
    let ep3 = ensure_egress_proxy(options(allow_only(&[])), Bind::default()).await;
    assert!(ep3.is_some(), "it comes back up");
    stop_egress_proxy().await;
}

#[tokio::test]
async fn lanes_starting_together_share_one_proxy_and_a_failed_start_releases_what_it_bound() {
    let _one = ONE.lock().await;
    let lane = || ensure_egress_proxy(options(allow_only(&[])), Bind::default());
    let (a, b, c) = tokio::join!(lane(), lane(), lane());
    assert!(a.is_some());
    assert_eq!((&b, &c), (&a, &a));
    stop_egress_proxy().await;

    // A free UDP port for the DNS listener, and a TCP port someone else holds for the HTTP one.
    let free = UdpSocket::bind((LOCAL, 0)).await.expect("bound");
    let dns_port = free.local_addr().expect("address").port();
    drop(free);
    let holder = TcpListener::bind((LOCAL, 0)).await.expect("bound");
    let bind = Bind {
        dns_port,
        http_port: holder.local_addr().expect("address").port(),
        ..Bind::default()
    };
    assert_eq!(
        ensure_egress_proxy(options(allow_only(&[])), bind).await,
        None
    );
    // The DNS listener the failed start bound is closed: its port can be bound again.
    UdpSocket::bind((LOCAL, dns_port)).await.expect("released");
    // And the next start is not held up by the failed one.
    assert!(lane().await.is_some());
    stop_egress_proxy().await;
}

/// Each test has its own runtime, and the listeners end with it: the next caller gets a proxy that answers.
#[test]
fn a_proxy_whose_runtime_ended_is_replaced() {
    let runtime = || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime")
    };
    let _one = ONE.blocking_lock();
    let start = || ensure_egress_proxy(options(allow_only(&[])), Bind::default());
    let first = runtime().block_on(start()).expect("started");
    let second = runtime();
    second.block_on(async {
        let endpoint = start().await.expect("started again");
        assert!(
            !first.resolv_conf.exists(),
            "the first one's file is removed"
        );
        let reply = exchange(
            endpoint.http_port,
            b"CONNECT evil.cn:443 HTTP/1.1\r\n\r\n",
            |_| {},
        )
        .await;
        assert!(reply.contains("403 Forbidden"), "{reply}");
        stop_egress_proxy().await;
    });
}
