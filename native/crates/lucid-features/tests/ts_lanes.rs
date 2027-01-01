// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The rules of `desktop/lane_holder.ts` and `desktop/lane_channel.ts` that need no holder and no
//! omp: who is ended and who is left alone, which record and which answer is trusted, and what a
//! lane's events look like on the wire. The tests with the real holder are in `lanes.rs`.

use std::cell::RefCell;

use lucid_features::lanes::channel::{
    ChannelHeaders, ChannelTarget, LaneChannels, channel_request_mac, read_engine_port,
    write_engine_endpoint,
};
use lucid_features::lanes::holder::{
    HolderIdentity, ProcessProbe, end_holder_process, holder_process_alive,
};
use lucid_features::lanes::manager::{is_lane_id, parse_stage_id};
use lucid_features::lanes::view::{LaneEvent, LaneStatus, ToolStatus};
use serde_json::json;

/// A process table: pid and start of what runs, and what was signaled.
#[derive(Default)]
struct Table {
    runs: Vec<(u32, &'static str)>,
    unreadable: Vec<u32>,
    sent: RefCell<Vec<String>>,
}

impl ProcessProbe for Table {
    fn start_of(&self, pid: u32) -> Option<String> {
        let found = self
            .runs
            .iter()
            .find(|(p, _)| *p == pid && !self.unreadable.contains(p));
        found.map(|(_, start)| (*start).to_owned())
    }
    fn kill(&self, pid: u32) {
        self.sent.borrow_mut().push(format!("kill {pid}"));
    }
    fn kill_group(&self, leader: u32) {
        self.sent.borrow_mut().push(format!("group {leader}"));
    }
    fn exists(&self, pid: u32) -> bool {
        self.runs.iter().any(|(p, _)| *p == pid)
    }
}

fn identity(start: Option<&str>, child_start: Option<&str>) -> HolderIdentity {
    HolderIdentity {
        pid: 100,
        child_pid: 200,
        start: start.map(str::to_owned),
        child_start: child_start.map(str::to_owned),
    }
}

#[cfg(unix)]
#[test]
fn ts_lane_holder_same_identities_the_agent_s_group_first_then_the_holder() {
    let table = Table {
        runs: vec![(100, "a"), (200, "b")],
        ..Table::default()
    };
    assert!(end_holder_process(&identity(Some("a"), Some("b")), &table));
    assert_eq!(*table.sent.borrow(), ["group 200", "kill 100"]);
}

#[test]
fn ts_lane_holder_a_pid_that_now_names_another_process_or_no_process_is_left_alone() {
    let table = Table {
        runs: vec![(100, "later"), (200, "later")],
        ..Table::default()
    };
    assert!(
        end_holder_process(&identity(Some("a"), Some("b")), &table),
        "it is gone"
    );
    let nothing = Table::default();
    assert!(end_holder_process(
        &identity(Some("a"), Some("b")),
        &nothing
    ));
    assert!(table.sent.borrow().is_empty() && nothing.sent.borrow().is_empty());
}

#[test]
fn ts_lane_holder_an_identity_never_sampled_is_never_trusted_and_a_live_pid_then_keeps_the_record()
{
    let table = Table {
        runs: vec![(100, "a"), (200, "b")],
        ..Table::default()
    };
    assert!(
        !end_holder_process(&identity(None, None), &table),
        "it may still run"
    );
    assert!(table.sent.borrow().is_empty());
    // Its start cannot be read now: nothing is signaled, and it counts as running.
    let blind = Table {
        runs: vec![(100, "a")],
        unreadable: vec![100],
        ..Table::default()
    };
    assert!(!end_holder_process(&identity(Some("a"), None), &blind));
    assert!(blind.sent.borrow().is_empty());
}

#[test]
fn ts_lane_holder_a_holder_is_alive_only_while_its_pid_names_the_recorded_process() {
    let table = Table {
        runs: vec![(100, "a")],
        ..Table::default()
    };
    assert!(holder_process_alive(100, Some("a"), &table));
    assert!(
        !holder_process_alive(100, Some("earlier"), &table),
        "the pid went to another"
    );
    assert!(
        holder_process_alive(100, None, &table),
        "no start on record: any process counts"
    );
    assert!(!holder_process_alive(300, Some("a"), &table));
    assert!(!holder_process_alive(0, None, &table));
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("lucid-lanes-ts-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[cfg(unix)]
#[test]
fn ts_lane_holder_a_record_that_names_another_endpoint_or_another_lane_is_not_trusted() {
    use lucid_features::lanes::holder::HolderPool;
    use std::os::unix::fs::PermissionsExt as _;
    let dir = temp("records");
    let pool = HolderPool::new(&dir, "/nonexistent/lucid-holder").expect("pool");
    let mode = std::fs::metadata(&dir)
        .expect("folder")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o700, "owner only");
    let record = |lane: &str, holder: &str, endpoint: String| {
        json!({
            "v": 1, "laneId": lane, "holderId": holder, "endpoint": endpoint, "token": "t".repeat(64),
            "pid": 1, "childPid": 2, "start": null, "childStart": null, "channel": "0f".repeat(32),
            "name": "n", "cwd": "/w", "model": "m", "sessionId": null, "canLoadSession": false,
            "turns": 0, "transcript": [], "supervised": false, "autoApprove": false, "remote": null,
            "hubSessionId": null, "createdAt": 1, "consumed": 0, "lastRequestId": 0, "inFlight": null,
        })
    };
    let sock = |holder: &str| {
        dir.join(format!("{holder}.sock"))
            .to_string_lossy()
            .into_owned()
    };
    let write = |file: &str, text: String| std::fs::write(dir.join(file), text).expect("written");
    write(
        "lane-00000001.lane.json",
        record(
            "lane-00000001",
            "lane-00000001-ab12",
            sock("lane-00000001-ab12"),
        )
        .to_string(),
    );
    // Another folder's socket, another lane's holder, a file under another lane's name, no JSON.
    write(
        "lane-00000002.lane.json",
        record(
            "lane-00000002",
            "lane-00000002-ab12",
            "/tmp/evil.sock".into(),
        )
        .to_string(),
    );
    write(
        "lane-00000003.lane.json",
        record(
            "lane-00000003",
            "lane-00000001-ab12",
            sock("lane-00000001-ab12"),
        )
        .to_string(),
    );
    write(
        "lane-00000004.lane.json",
        record(
            "lane-00000001",
            "lane-00000001-ab12",
            sock("lane-00000001-ab12"),
        )
        .to_string(),
    );
    write("lane-00000005.lane.json", "{".into());
    write("notes.txt", "not a record".into());
    let scan = pool.scan();
    let ids: Vec<&str> = scan.records.iter().map(|r| r.lane_id.as_str()).collect();
    assert_eq!(ids, ["lane-00000001"]);
    assert_eq!(
        scan.unreadable,
        [
            "lane-00000002.lane.json",
            "lane-00000003.lane.json",
            "lane-00000004.lane.json",
            "lane-00000005.lane.json"
        ]
    );
    // A newer holder on the lane keeps its record; the one it names goes.
    pool.remove_if("lane-00000001", "lane-00000001-ffff");
    assert_eq!(pool.all().len(), 1);
    pool.remove_if("lane-00000001", "lane-00000001-ab12");
    assert_eq!(pool.all().len(), 0);
    assert!(
        dir.join("lane-00000002.lane.json").is_file(),
        "what is not trusted is left for a person"
    );
    // Written owner-only, and read back as it was written.
    let kept = serde_json::from_value(record(
        "lane-00000001",
        "lane-00000001-ab12",
        sock("lane-00000001-ab12"),
    ))
    .expect("a record");
    pool.save(&kept).expect("saved");
    let file = dir.join("lane-00000001.lane.json");
    assert_eq!(
        std::fs::metadata(&file).expect("file").permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(pool.all(), [kept]);
    std::fs::remove_dir_all(&dir).expect("clean up");
}

/// Answers one connection on a Unix socket in an owner-only folder with `lines`, after each line
/// it reads.
#[cfg(unix)]
fn answers(name: &str, lines: &'static [&'static str]) -> (std::path::PathBuf, String) {
    use std::io::{BufRead as _, Write as _};
    use std::os::unix::fs::PermissionsExt as _;
    let dir = temp(name);
    std::fs::create_dir_all(&dir).expect("folder");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).expect("mode");
    let path = dir.join("h.sock");
    let listener = std::os::unix::net::UnixListener::bind(&path).expect("bound");
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("a client");
        let mut reader = std::io::BufReader::new(stream.try_clone().expect("clone"));
        let mut writer = stream;
        for line in lines {
            let mut heard = String::new();
            if reader.read_line(&mut heard).unwrap_or(0) == 0 {
                return;
            }
            assert!(
                !heard.contains("\"token\""),
                "the token never crosses the endpoint"
            );
            let _ = writer.write_all(format!("{line}\n").as_bytes());
        }
    });
    let endpoint = path.to_string_lossy().into_owned();
    (dir, endpoint)
}

#[cfg(unix)]
#[test]
fn ts_lane_holder_a_squatter_that_answers_ok_or_a_challenge_it_cannot_prove_is_refused() {
    use lucid_features::lanes::holder::HolderLink;
    let token = "a".repeat(64);
    let refused = |name: &str, lines: &'static [&'static str]| {
        let (dir, endpoint) = answers(name, lines);
        let error = HolderLink::connect(&endpoint, &token, 0).expect_err("refused");
        std::fs::remove_dir_all(dir).expect("clean up");
        error.replace(&endpoint, "<endpoint>")
    };
    let unproven = "<endpoint> did not prove it is this lane's holder";
    assert_eq!(
        refused(
            "ok",
            &[r#"{"v":2,"ok":true,"base":0,"end":0,"pid":1,"childPid":2}"#]
        ),
        unproven
    );
    assert_eq!(
        refused(
            "proof",
            &[r#"{"v":2,"nonce":"00112233445566778899aabbccddeeff","proof":"00"}"#]
        ),
        unproven
    );
    assert_eq!(refused("json", &["hello"]), "holder handshake is not JSON");
    // An old holder is refused by name.
    assert_eq!(
        refused("old", &[r#"{"v":1,"ok":false,"error":"bad token"}"#]),
        "holder refused the attach: it speaks handshake v1 and this engine v2 (a lucid-holder from another build; it ends by its own keep-for)"
    );
    assert_eq!(
        refused(
            "why",
            &[r#"{"v":2,"ok":false,"error":"offset 9 is no longer kept"}"#]
        ),
        "holder refused the attach: offset 9 is no longer kept"
    );
}

#[cfg(unix)]
#[test]
fn ts_lane_holder_a_socket_is_trusted_only_in_an_owner_only_folder_of_this_account() {
    use lucid_features::lanes::holder::{HolderLink, socket_folder_problem};
    use std::os::unix::fs::PermissionsExt as _;
    let (dir, endpoint) = answers("folder", &[]);
    assert_eq!(socket_folder_problem(&endpoint), None);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let problem = format!(
        "{} is not a 0700 folder of this account; the holder endpoint in it is not trusted",
        dir.display()
    );
    assert_eq!(socket_folder_problem(&endpoint), Some(problem.clone()));
    assert_eq!(
        HolderLink::connect(&endpoint, "t", 0).expect_err("not connected to"),
        problem
    );
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).expect("mode");
    let file = dir.join("plain");
    std::fs::write(&file, "").expect("file");
    let file = file.to_string_lossy().into_owned();
    assert_eq!(
        socket_folder_problem(&file),
        Some(format!("{file} is not a socket of this account"))
    );
    std::fs::remove_dir_all(dir).expect("clean up");
}

#[test]
fn ts_lane_channel_a_malformed_key_gives_the_lane_no_channel_and_knows_names_the_registered_key_only()
 {
    let channels = LaneChannels::new();
    let key = "ab".repeat(32);
    assert!(channels.register("lane-a", "not a key").is_err());
    channels.register("lane-b", &key).expect("registered");
    assert!(!channels.knows("lane-a", "not a key"));
    assert!(channels.knows("lane-b", &key));
    assert!(!channels.knows("lane-b", &"cd".repeat(32)));
    assert!(!channels.knows("lane-c", &key));
    channels.forget("lane-b");
    assert!(!channels.knows("lane-b", &key));
}

#[test]
fn a_full_cache_of_live_nonces_refuses_new_requests_and_forgets_none_early() {
    let channels = LaneChannels::new();
    let key = "ab".repeat(32);
    channels.register("lane-a", &key).expect("registered");
    let target = ChannelTarget::parse("/api/fleet/status").expect("target");
    let now = 1_800_000_000_000_i64;
    let ask = |n: u32, at: i64, now: i64| {
        let (nonce, time) = (format!("{n:032x}"), at.to_string());
        let mac = channel_request_mac(&key, &nonce, "GET", &target.signed(), &time, b"");
        let headers = ChannelHeaders {
            nonce: Some(&nonce),
            time: Some(&time),
            mac: Some(&mac),
        };
        channels
            .authenticate(headers, "GET", &target, b"", now)
            .is_some()
    };
    for n in 0..8192 {
        assert!(ask(n, now, now), "request {n}");
    }
    assert!(!ask(9000, now, now), "full of live nonces");
    assert!(!ask(0, now, now), "a remembered nonce is a replay");
    // Once their window is over the old ones go, and a new request is taken again.
    let later = now + 60_001;
    assert!(ask(9001, later, later));
    assert!(!ask(9001, later, later));
}

#[test]
fn the_endpoint_file_names_the_port_or_nothing() {
    let dir = temp("endpoint");
    std::fs::create_dir_all(&dir).expect("folder");
    let path = dir.join("engine-endpoint.json");
    assert_eq!(read_engine_port(&path), None);
    write_engine_endpoint(&path, 4317, 7).expect("written");
    assert_eq!(read_engine_port(&path), Some(4317));
    // A write that fails takes the old file with it: no file is better than a stale port.
    write_engine_endpoint(&path, 0, 7).expect_err("no port");
    assert!(!path.exists());
    for text in [
        "",
        "[]",
        r#"{"v":2,"port":4317}"#,
        r#"{"v":1,"port":70000}"#,
        r#"{"v":1,"port":"4317"}"#,
    ] {
        std::fs::write(&path, text).expect("file");
        assert_eq!(read_engine_port(&path), None, "{text}");
    }
    std::fs::remove_dir_all(&dir).expect("clean up");
}

#[test]
fn ids_have_one_shape() {
    assert!(is_lane_id("lane-0123abcd"));
    for id in [
        "lane-0123ABCD",
        "lane-0123abc",
        "lane-0123abcde",
        "lane_0123abcd",
        "0123abcd",
        "",
    ] {
        assert!(!is_lane_id(id), "{id}");
    }
    assert_eq!(parse_stage_id(&json!("stage_01-A")), Some("stage_01-A"));
    for raw in [
        json!("short"),
        json!("has space in it"),
        json!(12_345_678),
        json!(null),
        json!("x".repeat(65)),
    ] {
        assert_eq!(parse_stage_id(&raw), None, "{raw}");
    }
}

#[test]
fn events_go_out_in_the_shape_the_cards_read() {
    let tool = |status, elapsed_ms| LaneEvent::Tool {
        id: Some("c1".into()),
        name: "execute".into(),
        detail: "ls".into(),
        code: None,
        input: Some("{}".into()),
        intent: None,
        status,
        elapsed_ms,
    };
    let text = |event: LaneEvent| event.to_json().to_string();
    assert_eq!(
        text(tool(Some(ToolStatus::Open), None)),
        r#"{"type":"tool","id":"c1","status":"open","name":"execute","detail":"ls","input":"{}"}"#
    );
    assert_eq!(
        text(tool(Some(ToolStatus::Failed), Some(12))),
        r#"{"type":"tool","id":"c1","name":"execute","detail":"ls","input":"{}","status":"failed","elapsedMs":12}"#
    );
    assert_eq!(
        text(LaneEvent::Token("a\"b".into())),
        r#"{"type":"token","text":"a\"b"}"#
    );
    assert_eq!(
        text(LaneEvent::Status(LaneStatus::NeedsApproval)),
        r#"{"type":"status","status":"needs-approval"}"#
    );
    assert_eq!(text(LaneEvent::Done), r#"{"type":"done"}"#);
    assert_eq!(
        text(LaneEvent::Error("no".into())),
        r#"{"type":"error","message":"no"}"#
    );
    assert_eq!(
        text(LaneEvent::Staged(2)),
        r#"{"type":"staged","queued":2}"#
    );
    assert_eq!(
        text(LaneEvent::AutoApproved {
            summary: "run".into(),
            mode: "auto"
        }),
        r#"{"type":"auto-approved","summary":"run","mode":"auto"}"#
    );
    let stopped = LaneEvent::Health {
        action: "recover",
        reason: "why".into(),
        needs_user: true,
    };
    assert_eq!(
        text(stopped),
        r#"{"type":"health","action":"recover","needsUser":true,"reason":"why"}"#
    );
    for status in [
        "starting",
        "working",
        "needs-approval",
        "awaiting-input",
        "done",
        "error",
        "stopped",
    ] {
        assert_eq!(
            LaneStatus::parse(status).map(LaneStatus::as_str),
            Some(status)
        );
    }
    assert_eq!(LaneStatus::parse("parked"), None);
}
