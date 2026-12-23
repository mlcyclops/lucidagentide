// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/netdiag.test.ts`, one test per TS test, then the watcher's own branches (the TS leaves
//! them to a demo script).

use std::net::TcpListener;

use lucid_relay_client::netdiag::{
    NetDiagView, NetDiagWatcher, NetEventKind, NetProbe, NetSocket, ProbeState, Snapshot, WatchLog,
    diff_sockets, is_loopback, parse_lsof_line, parse_netstat_line, parse_tasklist_csv, port_of,
    probe, relevant,
};

/// A socket on a loopback `local` address unless `public` says otherwise.
fn sock(local: &str, state: &str, port: i64) -> NetSocket {
    NetSocket {
        proto: "TCP".into(),
        local: local.into(),
        foreign: String::new(),
        state: state.into(),
        pid: "1".into(),
        proc: "x".into(),
        port: Some(port),
        loopback: true,
    }
}

fn public(local: &str, state: &str, port: i64) -> NetSocket {
    NetSocket {
        loopback: false,
        ..sock(local, state, port)
    }
}

fn snap(sockets: &[&NetSocket]) -> Snapshot {
    sockets.iter().map(|s| (*s).clone()).collect()
}

fn pids(pid: &str) -> String {
    format!("pid {pid}")
}

#[test]
fn ts_netdiag_ports_from_v4_and_v6_addresses() {
    assert_eq!(port_of("127.0.0.1:1455"), Some(1455));
    assert_eq!(port_of("[::1]:1455"), Some(1455));
    assert_eq!(port_of("0.0.0.0:5173"), Some(5173));
    assert_eq!(port_of("*:*"), None);
}

#[test]
fn ts_netdiag_loopback_detection_covers_v4_and_v6() {
    assert!(is_loopback("127.0.0.1:1455"));
    assert!(is_loopback("[::1]:1455"));
    assert!(!is_loopback("0.0.0.0:5173"));
    assert!(!is_loopback("192.168.1.5:443"));
}

#[test]
fn ts_netdiag_a_tcp_listening_row_maps_to_a_loopback_listener() {
    let s = parse_netstat_line(
        "  TCP    127.0.0.1:1455         0.0.0.0:0              LISTENING       1234",
        |pid| {
            if pid == "1234" {
                "omp.exe".into()
            } else {
                pids(pid)
            }
        },
    )
    .expect("a row");
    assert_eq!(
        (&*s.proto, &*s.local, &*s.state, &*s.pid, &*s.proc),
        ("TCP", "127.0.0.1:1455", "LISTENING", "1234", "omp.exe")
    );
    assert_eq!((s.port, s.loopback), (Some(1455), true));
}

#[test]
fn ts_netdiag_a_udp_row_has_no_state_and_the_pid_shifts() {
    let s = parse_netstat_line(
        "  UDP    127.0.0.1:1900         *:*                                   4567",
        pids,
    )
    .expect("a row");
    assert_eq!((&*s.proto, &*s.state, &*s.pid), ("UDP", "", "4567"));
    assert_eq!((s.port, s.loopback), (Some(1900), true));
}

#[test]
fn ts_netdiag_headers_and_blank_lines_are_skipped() {
    for line in [
        "  Proto  Local Address          Foreign Address        State           PID",
        "",
        "Active Connections",
    ] {
        assert_eq!(parse_netstat_line(line, pids), None, "{line:?}");
    }
}

#[test]
fn ts_netdiag_an_lsof_listen_row_becomes_a_listening_socket() {
    let s =
        parse_lsof_line("omp     1234 operator   7u  IPv4 0x1  0t0  TCP 127.0.0.1:1455 (LISTEN)")
            .expect("a row");
    assert_eq!(
        (&*s.proto, &*s.local, &*s.state, &*s.pid, &*s.proc),
        ("TCP", "127.0.0.1:1455", "LISTENING", "1234", "omp")
    );
    assert_eq!((s.port, s.loopback), (Some(1455), true));
}

#[test]
fn ts_netdiag_an_established_row_splits_local_and_foreign() {
    let s = parse_lsof_line(
        "firefox 9999 operator  30u  IPv4 0x2  0t0  TCP 127.0.0.1:53998->127.0.0.1:1455 (ESTABLISHED)",
    )
    .expect("a row");
    assert_eq!(
        (&*s.local, &*s.foreign, &*s.state),
        ("127.0.0.1:53998", "127.0.0.1:1455", "ESTABLISHED")
    );
    assert_eq!((s.port, s.loopback), (Some(53998), true));
}

#[test]
fn ts_netdiag_the_lsof_header_line_is_skipped() {
    assert_eq!(
        parse_lsof_line("COMMAND   PID USER   FD   TYPE DEVICE SIZE/OFF NODE NAME"),
        None
    );
}

#[test]
fn ts_netdiag_tasklist_maps_pid_to_image_name() {
    let m = parse_tasklist_csv(
        "\"omp.exe\",\"1234\",\"Console\",\"1\",\"52,340 K\"\r\n\"chrome.exe\",\"42\",\"Console\",\"1\",\"9,000 K\"",
    );
    assert_eq!(m.get("1234").map(String::as_str), Some("omp.exe"));
    assert_eq!(m.get("42").map(String::as_str), Some("chrome.exe"));
    assert_eq!(m.len(), 2);
}

#[test]
fn ts_netdiag_keeps_loopback_traffic_and_every_listener() {
    assert!(relevant(&sock("", "ESTABLISHED", 0)));
    assert!(relevant(&public("", "LISTENING", 0)));
    assert!(!relevant(&public("", "ESTABLISHED", 0)));
}

#[test]
fn ts_netdiag_a_new_listener_on_a_watched_port_is_a_candidate() {
    let s = sock("127.0.0.1:1455", "LISTENING", 1455);
    let ev = diff_sockets(&snap(&[]), &snap(&[&s]), 1000, &[1455]);
    assert_eq!(ev.len(), 1);
    assert_eq!(
        (
            ev[0].kind,
            ev[0].port,
            ev[0].proc.as_deref(),
            ev[0].candidate
        ),
        (NetEventKind::Listener, Some(1455), Some("x"), Some(true))
    );
}

#[test]
fn ts_netdiag_a_closed_socket_emits_close_and_an_unwatched_public_listener_is_no_candidate() {
    let s = sock("127.0.0.1:1455", "LISTENING", 1455);
    let closed = diff_sockets(&snap(&[&s]), &snap(&[]), 2000, &[1455]);
    assert_eq!(
        (closed[0].kind, closed[0].port),
        (NetEventKind::Close, Some(1455))
    );
    let public = public("0.0.0.0:8080", "LISTENING", 8080);
    let ev = diff_sockets(&snap(&[]), &snap(&[&public]), 3000, &[1455]);
    assert_eq!(
        (ev[0].kind, ev[0].candidate),
        (NetEventKind::Listener, Some(false))
    );
}

/// The TS tests only use loopback sockets here; a callback server may bind every address.
#[test]
fn a_public_listener_on_a_watched_port_is_a_candidate() {
    let s = public("0.0.0.0:1455", "LISTENING", 1455);
    let ev = diff_sockets(&snap(&[]), &snap(&[&s]), 1000, &[1455]);
    assert_eq!(ev[0].candidate, Some(true));
}

#[test]
fn ts_netdiag_an_unchanged_snapshot_produces_no_events() {
    let s = sock("127.0.0.1:1455", "LISTENING", 1455);
    assert_eq!(diff_sockets(&snap(&[&s]), &snap(&[&s]), 4000, &[1455]), []);
}

fn probed(state: ProbeState) -> Vec<NetProbe> {
    vec![NetProbe { port: 1455, state }]
}

#[test]
fn the_first_tick_is_a_silent_baseline_then_changes_are_events() {
    let a = sock("127.0.0.1:1455", "LISTENING", 1455);
    let mut log = WatchLog::default();
    log.record(
        1,
        probed(ProbeState::Closed),
        Some(snap(&[&a])),
        Vec::new(),
        &[1455],
    );
    assert_eq!(log.events(), []);
    log.record(
        2,
        probed(ProbeState::Open),
        Some(snap(&[])),
        Vec::new(),
        &[1455],
    );
    let got: Vec<(NetEventKind, &str)> = log
        .events()
        .iter()
        .map(|e| (e.kind, e.text.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            (NetEventKind::Probe, "probe 127.0.0.1:1455 closed -> open"),
            (NetEventKind::Close, "TCP 127.0.0.1:1455  LISTENING"),
        ]
    );
}

#[test]
fn a_failed_capture_keeps_the_last_snapshot() {
    let a = sock("127.0.0.1:1455", "LISTENING", 1455);
    let mut log = WatchLog::default();
    log.record(1, Vec::new(), Some(snap(&[&a])), Vec::new(), &[]);
    log.record(2, Vec::new(), None, Vec::new(), &[]);
    log.record(3, Vec::new(), Some(snap(&[&a])), Vec::new(), &[]);
    assert_eq!(log.events(), []);
}

#[test]
fn events_and_dns_names_are_capped_keeping_the_newest() {
    let mut log = WatchLog::default();
    let many: Vec<NetSocket> = (0..450)
        .map(|i| sock(&format!("127.0.0.1:{i}"), "LISTENING", i))
        .collect();
    let names: Vec<String> = (0..120).map(|i| format!("host{i}")).collect();
    log.record(1, Vec::new(), Some(snap(&[])), Vec::new(), &[]);
    log.record(2, Vec::new(), Some(many.into_iter().collect()), names, &[]);
    assert_eq!(log.events().len(), 400);
    assert_eq!(log.events()[0].port, Some(50));
    assert_eq!(log.dns().len(), 100);
    assert_eq!(log.dns()[0], "host20");
    // A name seen once stays seen after it falls off the list.
    log.record(
        3,
        Vec::new(),
        None,
        vec!["host0".into(), " new \r".into(), String::new()],
        &[],
    );
    assert_eq!(log.dns().last().map(String::as_str), Some("new"));
    assert!(!log.dns().contains(&"host0".to_owned()));
}

#[test]
fn a_view_sorts_listeners_by_port_and_keeps_only_tcp_connections() {
    let high = sock("127.0.0.1:9", "LISTENING", 9);
    let low = sock("127.0.0.1:2", "LISTENING", 2);
    let conn = sock("127.0.0.1:5", "ESTABLISHED", 5);
    let udp = NetSocket {
        proto: "UDP".into(),
        ..sock("127.0.0.1:6", "", 6)
    };
    let mut log = WatchLog::default();
    log.record(
        1,
        Vec::new(),
        Some(snap(&[&high, &conn, &low, &udp])),
        Vec::new(),
        &[],
    );
    assert_eq!(log.listeners(), [&low, &high]);
    assert_eq!(log.connections(), [&conn]);
}

#[test]
fn the_probe_tells_an_open_port_from_a_closed_one() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("an ephemeral port");
    let port = listener.local_addr().expect("bound").port();
    assert_eq!(probe(port), ProbeState::Open);
    drop(listener);
    let closed = probe(port);
    // Windows tries a refused local connection again before it reports it, so the probe's own time
    // limit can come first.
    let as_expected =
        closed == ProbeState::Closed || (cfg!(windows) && closed == ProbeState::Timeout);
    assert!(as_expected, "{closed:?}");
}

#[test]
fn the_watcher_widens_its_ports_and_reports_start_and_stop() {
    let mut w = NetDiagWatcher::default();
    let idle = w.view();
    assert!(!idle.watching);
    assert_eq!(idle.ports, [1455, 54545, 8085]);
    assert_eq!(idle.started_at, None);
    w.start(Some(&[8085, 7000, 7000]));
    let v = w.view();
    assert_eq!(v.ports, [1455, 54545, 8085, 7000]);
    assert_eq!(v.watching, v.supported);
    assert_eq!(v.started_at.is_some(), v.supported);
    // `ensure` leaves a running watcher alone; `start` retargets it without a restart.
    w.ensure(Some(&[7001]));
    if v.supported {
        assert_eq!(w.view().ports, [1455, 54545, 8085, 7000]);
        w.start(Some(&[7001]));
        assert_eq!(w.view().ports, [1455, 54545, 8085, 7001]);
        assert_eq!(w.view().started_at, v.started_at);
    }
    w.stop();
    assert!(!w.view().watching);
    assert_eq!(w.view().started_at, None);
}

#[test]
fn the_view_serializes_like_the_engine_reply() {
    let json = NetDiagWatcher::default().view().to_json();
    let keys: Vec<&str> = json
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "watching",
            "platform",
            "supported",
            "ports",
            "probes",
            "listeners",
            "connections",
            "dns",
            "events",
            "startedAt"
        ]
    );
    assert!(json["startedAt"].is_null());
    let mut log = WatchLog::default();
    log.record(
        1,
        probed(ProbeState::Closed),
        Some(snap(&[])),
        Vec::new(),
        &[],
    );
    log.record(2, probed(ProbeState::Timeout), None, Vec::new(), &[]);
    assert_eq!(
        log.events()[0].to_json(),
        serde_json::json!({"at": 2, "kind": "probe", "text": "probe 127.0.0.1:1455 closed -> timeout", "port": 1455})
    );
}

/// Not in the TS file: the resolver cache is the list of hosts the person visited.
#[test]
fn debug_prints_no_dns_names() {
    let mut log = WatchLog::default();
    log.record(1, Vec::new(), None, vec!["s3cret.example".into()], &[]);
    let view = NetDiagView {
        dns: log.dns().to_vec(),
        ..NetDiagWatcher::default().view()
    };
    let shown = format!("{log:?} {view:?}");
    assert!(!shown.contains("s3cret"), "{shown}");
}
