// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The cases U1 and U3 of `harness/launcher/tui_unattended.test.ts` at the proxy of the process: with nobody to ask,
//! a host nobody allowed is refused at once and reported once to the audit callback, and a host in `allowHosts` of
//! `lucid-egress.json` passes. The files are the ones of that test, read from a scratch folder; every socket is on
//! `127.0.0.1`. One test, as the proxy is the one of this process.

use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lucid_policy::egress_policy::load_egress;
use lucid_policy::egress_proxy::{
    Action, Bind, BlockAudit, Channel, Decide, Options, audit_sink, decide_for_child,
    ensure_egress_proxy, judge_target, stop_egress_proxy,
};
use lucid_policy::network_whitelist::{WhitelistContext, load_whitelist};
use lucid_policy::resolved::{Lists, Resolver};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::time::timeout;

const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;
/// The longest a refusal may take; a wait for a person would be longer.
const BOUND: Duration = Duration::from_secs(3);

/// Sends `request` to the proxy and reads its whole answer.
async fn ask_http(port: u16, request: &str) -> String {
    let mut c = TcpStream::connect((LOCAL, port)).await.expect("proxy");
    c.write_all(request.as_bytes()).await.expect("sent");
    let mut reply = String::new();
    let read = timeout(BOUND, c.read_to_string(&mut reply)).await;
    assert!(read.is_ok(), "no answer inside the bound: {reply}");
    reply
}

/// An A query for `name`; the answer's code.
async fn ask_dns(port: u16, name: &str) -> u8 {
    let mut q = vec![0x12, 0x34, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in name.split('.') {
        q.push(u8::try_from(label.len()).expect("a label"));
        q.extend_from_slice(label.as_bytes());
    }
    q.extend([0, 0, 1, 0, 1]);
    let socket = UdpSocket::bind((LOCAL, 0)).await.expect("bound");
    socket.send_to(&q, (LOCAL, port)).await.expect("sent");
    let mut buf = [0; 512];
    let n = timeout(BOUND, socket.recv(&mut buf))
        .await
        .expect("an answer inside the bound")
        .expect("read");
    assert!(n >= 12, "a DNS answer");
    buf[3] & 0x0f
}

/// The rules over the two files of the TypeScript test: `allowed.example` in `allowHosts`, Allow all websites off.
fn rules_of_the_files() -> Decide {
    let home = std::env::temp_dir().join(format!("lucid-unattended-{}", std::process::id()));
    fs::create_dir_all(&home).expect("scratch home");
    let (egress_at, whitelist_at) = (
        home.join("lucid-egress.json"),
        home.join("lucid-whitelist.json"),
    );
    fs::write(&egress_at, r#"{"allowHosts":["allowed.example"]}"#).expect("written");
    // Allow all websites is on by default; these cases are about the hosts it leaves to a person, so it is off.
    fs::write(
        &whitelist_at,
        r#"{"posture":{"allowAll":false,"allowWebSearch":false}}"#,
    )
    .expect("written");
    let (egress, whitelist) = (load_egress(&egress_at), load_whitelist(&whitelist_at));
    fs::remove_dir_all(&home).expect("cleanup");
    Arc::new(move |host, addresses| {
        let lists = Lists {
            ctx: &WhitelistContext::default(),
            managed: None,
            whitelist: &whitelist,
            egress: &egress,
        };
        decide_for_child(host, lists, addresses)
    })
}

/// A callback that panics does not end mediation: the next host is refused as before.
async fn a_callback_that_panics_changes_nothing(decide: Decide) {
    let mut options = Options::new(decide);
    options.upstream = None;
    options.on_event = Some(audit_sink(|_| panic!("the audit trail is down")));
    let endpoint = ensure_egress_proxy(options, Bind::default())
        .await
        .expect("started");
    for host in ["one.example", "two.example"] {
        assert_eq!(ask_dns(endpoint.dns_port, host).await, 5, "{host}");
        let request = format!("CONNECT {host}:443 HTTP/1.1\r\n\r\n");
        let reply = ask_http(endpoint.http_port, &request).await;
        assert!(reply.starts_with("HTTP/1.1 403 Forbidden"), "{reply}");
    }
    stop_egress_proxy().await;
}

#[tokio::test]
async fn a_host_nobody_allowed_is_refused_at_once_and_audited_once_and_an_allowed_host_passes() {
    let decide = rules_of_the_files();
    let audits = Arc::new(Mutex::new(Vec::<BlockAudit>::new()));
    let keep = Arc::clone(&audits);
    let lookups = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&lookups);
    let resolve: Resolver = Arc::new(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(vec![SocketAddr::new(LOCAL.into(), 0)]) })
    });
    // The DNS server allowed queries go to: it answers nothing, and counts.
    let upstream = UdpSocket::bind((LOCAL, 0)).await.expect("bound");
    let upstream_at = upstream.local_addr().expect("address");
    let asked = Arc::new(AtomicUsize::new(0));
    let hits = Arc::clone(&asked);
    tokio::spawn(async move {
        let mut buf = [0; 512];
        while upstream.recv_from(&mut buf).await.is_ok() {
            hits.fetch_add(1, Ordering::SeqCst);
        }
    });
    let mut options = Options::new(Arc::clone(&decide));
    options.resolve = resolve;
    options.upstream = Some(upstream_at);
    options.limits.upstream = Duration::from_millis(200);
    options.on_event = Some(audit_sink(move |audit| {
        keep.lock().expect("lock").push(audit.clone());
    }));
    // Port 53 is taken when it can be had, as the launcher asks for it; either way the proxy is up.
    let bind = Bind {
        dns_port: 53,
        ..Bind::default()
    };
    let endpoint = ensure_egress_proxy(options, bind).await.expect("started");
    assert_eq!(
        endpoint.resolv_conf_to_bind().is_some(),
        endpoint.dns_port == 53,
        "the resolv.conf is handed on with port 53 only"
    );

    // U1: denied at once, without a question, and the answer names the host.
    let began = Instant::now();
    let reply = ask_http(
        endpoint.http_port,
        "CONNECT blocked.example:443 HTTP/1.1\r\n\r\n",
    )
    .await;
    assert!(began.elapsed() < BOUND, "{:?}", began.elapsed());
    assert_eq!(
        reply,
        "HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\nLUCID egress proxy: blocked.example denied (prompt-not-auto-allowed).\r\n"
    );
    assert_eq!(
        lookups.load(Ordering::SeqCst),
        0,
        "a refused name is not looked up"
    );

    // U1: the refusal is one audit event naming the host, however often and on whichever listener it is asked for.
    for _ in 0..3 {
        assert_eq!(ask_dns(endpoint.dns_port, "audited.example").await, 5);
        let request = "GET http://audited.example/x HTTP/1.1\r\n\r\n";
        assert!(
            ask_http(endpoint.http_port, request)
                .await
                .starts_with("HTTP/1.1 403 Forbidden")
        );
    }
    assert_eq!(
        asked.load(Ordering::SeqCst),
        0,
        "a refused name is not asked upstream"
    );
    let seen = audits.lock().expect("lock").clone();
    assert_eq!(
        seen,
        [
            BlockAudit {
                kind: "subprocess_egress_blocked",
                tool: "subprocess-connect",
                channel: Channel::Connect,
                host: "blocked.example".to_owned(),
                reason: "subprocess CONNECT to blocked.example denied (prompt-not-auto-allowed)"
                    .to_owned(),
            },
            BlockAudit {
                kind: "dns_query_blocked",
                tool: "subprocess-dns",
                channel: Channel::Dns,
                host: "audited.example".to_owned(),
                reason: "subprocess DNS to audited.example denied (prompt-not-auto-allowed)"
                    .to_owned(),
            },
        ]
    );

    // U3: a host in allowHosts passes, with nobody asked: its query goes to the upstream, and nothing is audited.
    assert_eq!(
        judge_target("allowed.example:443", &decide, &[]).action,
        Action::Allow
    );
    ask_dns(endpoint.dns_port, "allowed.example").await;
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(audits.lock().expect("lock").len(), 2);

    stop_egress_proxy().await;
    a_callback_that_panics_changes_nothing(decide).await;
}
