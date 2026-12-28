// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The cases U1 and U3 of `harness/launcher/tui_unattended.test.ts` at the proxy of the process: with nobody to ask,
//! a host nobody allowed is refused at once and reported once to the audit callback, and a host in `allowHosts` of
//! `lucid-egress.json` passes. The proxy reads the files of that test under a scratch home, as a launcher's does;
//! every socket is on `127.0.0.1`. Single test in its own binary: it edits the process environment, and the proxy is
//! the one of this process.

use std::fs;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lucid_policy::egress_proxy::{
    Action, Bind, BlockAudit, Channel, audit_sink, ensure_egress_proxy, judge_target, live_decide,
    stop_egress_proxy,
};
use lucid_policy::network_whitelist::WhitelistContext;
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

fn refusal(kind: &'static str, channel: Channel, host: &str) -> BlockAudit {
    let (tool, what) = match channel {
        Channel::Dns => ("subprocess-dns", "DNS"),
        Channel::Connect => ("subprocess-connect", "CONNECT"),
    };
    BlockAudit {
        kind,
        tool,
        channel,
        host: host.to_owned(),
        reason: format!("subprocess {what} to {host} denied (prompt-not-auto-allowed)"),
    }
}

/// A callback that panics does not end mediation: the next host is refused as before.
async fn a_callback_that_panics_changes_nothing() {
    let sink = audit_sink(|_| panic!("the audit trail is down"));
    let endpoint = ensure_egress_proxy(Some(sink), Bind::default())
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

async fn refused_at_once_audited_once_and_an_allowed_host_passes() {
    let audits = Arc::new(Mutex::new(Vec::<BlockAudit>::new()));
    let keep = Arc::clone(&audits);
    let sink = audit_sink(move |audit| keep.lock().expect("lock").push(audit.clone()));
    // Port 53 is taken when it can be had, as the launcher asks for it; either way the proxy is up.
    let bind = Bind {
        dns_port: 53,
        ..Bind::default()
    };
    let endpoint = ensure_egress_proxy(Some(sink), bind)
        .await
        .expect("started");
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
        "HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\nLUCID egress proxy: blocked.example denied (prompt-not-auto-allowed).\r\n",
        "the refusal of a host nobody allowed"
    );

    // U1: the refusal is one audit event naming the host, however often and on whichever listener it is asked for.
    for _ in 0..3 {
        assert_eq!(
            ask_dns(endpoint.dns_port, "audited.example").await,
            5,
            "REFUSED"
        );
        let request = "GET http://audited.example/x HTTP/1.1\r\n\r\n";
        let reply = ask_http(endpoint.http_port, request).await;
        assert!(reply.starts_with("HTTP/1.1 403 Forbidden"), "{reply}");
    }
    // The proxy of the process takes a list entry as the session's own gate does: `*.in.test` opens no host.
    let reply = ask_http(endpoint.http_port, "CONNECT a.in.test:443 HTTP/1.1\r\n\r\n").await;
    assert!(reply.starts_with("HTTP/1.1 403 Forbidden"), "{reply}");
    assert_eq!(
        *audits.lock().expect("lock"),
        [
            refusal(
                "subprocess_egress_blocked",
                Channel::Connect,
                "blocked.example"
            ),
            refusal("dns_query_blocked", Channel::Dns, "audited.example"),
            refusal("subprocess_egress_blocked", Channel::Connect, "a.in.test"),
        ],
        "one event per refused host"
    );

    // U3: a host in allowHosts passes, with nobody asked. Decided here, not dialed: no test leaves the machine.
    let decide = live_decide(WhitelistContext::default());
    assert_eq!(
        judge_target("allowed.example:443", &decide, &[]).action,
        Action::Allow,
        "a host in allowHosts"
    );
    stop_egress_proxy().await;
}

#[test]
fn a_host_nobody_allowed_is_refused_at_once_and_audited_once_and_an_allowed_host_passes() {
    let home = std::env::temp_dir().join(format!("lucid-unattended-{}", std::process::id()));
    let omp = home.join(".omp");
    fs::create_dir_all(&omp).expect("scratch home");
    fs::write(
        omp.join("lucid-egress.json"),
        r#"{"allowHosts":["allowed.example","*.in.test"]}"#,
    )
    .expect("written");
    // Allow all websites is on by default; these cases are about the hosts it leaves to a person, so it is off.
    fs::write(
        omp.join("lucid-whitelist.json"),
        r#"{"posture":{"allowAll":false,"allowWebSearch":false}}"#,
    )
    .expect("written");
    // SAFETY: the only test in this binary, and no other thread runs yet, so nothing else reads the environment.
    unsafe { std::env::set_var("HOME", &home) };
    // SAFETY: as above. The home folder of Windows.
    unsafe { std::env::set_var("USERPROFILE", &home) };
    // SAFETY: as above.
    unsafe { std::env::remove_var("LUCID_MANAGED_CONFIG") };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    runtime.block_on(async {
        refused_at_once_audited_once_and_an_allowed_host_passes().await;
        a_callback_that_panics_changes_nothing().await;
    });
    fs::remove_dir_all(&home).expect("cleanup");
}
