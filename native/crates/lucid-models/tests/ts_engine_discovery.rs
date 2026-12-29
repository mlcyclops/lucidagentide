// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/engine_discovery.test.ts`. Mapping: PORTING.md, section `engine_discovery`.

use std::fs;
use std::io::{self, Read as _, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;

use lucid_base::processes::pid_alive;
use lucid_models::engine_discovery::*;

/// A private temp folder, removed on drop.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "lucid-disc-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("temp dir");
        #[cfg(unix)]
        mode(&path, 0o700);
        Self(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn mode(path: &Path, bits: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(bits)).expect("chmod");
}

#[cfg(unix)]
fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::MetadataExt as _;
    fs::metadata(path).expect("stat").mode() & 0o777
}

fn d() -> EngineDiscovery {
    EngineDiscovery {
        record: EngineNonceRecord {
            pid: 4242,
            port: 5319,
            nonce: "nonce-a".into(),
            version: "2.3.0".into(),
            flavor: "agent".into(),
            started_at: "2026-09-28T10:00:00.000Z".into(),
        },
        token: "tok-a".into(),
    }
}

fn on_port(port: u16, started_at: &str) -> EngineDiscovery {
    let mut out = d();
    out.record.port = port;
    out.record.started_at = started_at.into();
    out
}

const LAUNCH_JSON: &str = r#""v":1,"pid":4242,"port":5319,"nonce":"nonce-a","version":"2.3.0","flavor":"agent","startedAt":"2026-09-28T10:00:00.000Z""#;

/// The token-bearing JSON with one field replaced by `with` (an empty `with` drops it).
fn raw_with(field: &str, with: &str) -> String {
    let all = format!(r#"{LAUNCH_JSON},"token":"tok-a""#);
    let parts: Vec<String> = all
        .split(',')
        .filter_map(|p| {
            if p.starts_with(&format!("\"{field}\":")) {
                (!with.is_empty()).then(|| format!("\"{field}\":{with}"))
            } else {
                Some(p.to_owned())
            }
        })
        .collect();
    format!("{{{}}}", parts.join(","))
}

fn ports<T>(found: &[(PathBuf, T)], port: impl Fn(&T) -> u16) -> Vec<u16> {
    found.iter().map(|(_, r)| port(r)).collect()
}

#[test]
fn ts_engine_discovery_write_round_trips_and_the_file_is_owner_only() {
    let dir = Dir::new();
    let p = discovery_path(&dir.0, 5319);
    write_discovery(&p, &d()).expect("write");
    assert_eq!(read_discovery(&p), Some(d()));
    #[cfg(unix)]
    assert_eq!(mode_of(&p), 0o600);
}

#[test]
fn ts_engine_discovery_overwrite_by_a_new_launch_leaves_exactly_the_new_content() {
    let dir = Dir::new();
    let p = discovery_path(&dir.0, 5319);
    let mut old = d();
    old.record.nonce = "old".into();
    write_discovery(&p, &old).expect("write");
    let mut new = d();
    new.record.nonce = "new".into();
    new.record.pid = 4343;
    write_discovery(&p, &new).expect("write");
    assert_eq!(read_discovery(&p), Some(new));
    assert_eq!(fs::read_dir(&dir.0).expect("list").count(), 1);
}

#[test]
fn ts_engine_discovery_off_shape_content_is_null_never_a_guess() {
    assert_eq!(parse_discovery(&raw_with("none", "")), Some(d()));
    for raw in [
        "not json".to_owned(),
        "[]".to_owned(),
        "null".to_owned(),
        raw_with("v", "2"),
        raw_with("port", "\"5319\""),
        raw_with("port", "0"),
        raw_with("port", "65536"),
        raw_with("pid", "1.5"),
        raw_with("pid", "-1"),
        raw_with("token", "\"\""),
        raw_with("nonce", "\"  \""),
        raw_with("token", ""),
    ] {
        assert_eq!(parse_discovery(&raw), None, "{raw}");
    }
    let dir = Dir::new();
    assert_eq!(read_discovery(&dir.0.join("engine-discovery-9.json")), None);
}

#[test]
fn ts_engine_discovery_listing_surfaces_parseable_files_newest_first_and_ignores_junk() {
    let dir = Dir::new();
    for (port, at) in [
        (5319, "2026-09-28T10:00:00.000Z"),
        (5320, "2026-09-28T11:00:00.000Z"),
    ] {
        write_discovery(&discovery_path(&dir.0, port), &on_port(port, at)).expect("write");
    }
    for (name, body) in [
        ("engine-discovery-9999.json", "torn{"),
        ("settings.json", "{}"),
    ] {
        fs::write(dir.0.join(name), body).expect("junk");
        #[cfg(unix)]
        mode(&dir.0.join(name), 0o600);
    }
    let got = list_discoveries(&dir.0);
    assert_eq!(ports(&got, |d| d.record.port), [5320, 5319]);
    assert_eq!(list_discoveries(&dir.0.join("no-such-dir")), []);
}

#[test]
fn ts_engine_discovery_verification_demands_our_nonce_back() {
    let reply = |ok: bool, body: &'static str| {
        move || {
            Ok(HealthResponse {
                ok,
                body: body.as_bytes().to_vec(),
            })
        }
    };
    let n = "nonce-a";
    assert!(verify_discovery_with(
        n,
        reply(true, r#"{"ok":true,"nonce":"nonce-a"}"#)
    ));
    for body in [
        r#"{"ok":true,"nonce":"impostor"}"#,
        r#"{"ok":true}"#,
        r#"{"ok":true,"nonce":null}"#,
        "not json",
    ] {
        assert!(!verify_discovery_with(n, reply(true, body)), "{body}");
    }
    assert!(!verify_discovery_with(n, || Err(
        io::ErrorKind::ConnectionRefused.into()
    )));
    assert!(!verify_discovery_with(n, reply(false, "{}")));
    assert!(!verify_discovery_with(
        n,
        reply(false, r#"{"ok":true,"nonce":"nonce-a"}"#)
    ));
}

#[test]
fn ts_engine_discovery_removal_is_idempotent() {
    let dir = Dir::new();
    let p = discovery_path(&dir.0, 5319);
    write_discovery(&p, &d()).expect("write");
    remove_discovery(&p);
    assert_eq!(read_discovery(&p), None);
    remove_discovery(&p);
}

#[test]
fn ts_engine_discovery_a_stale_file_goes_only_when_its_process_is_gone() {
    let dir = Dir::new();
    let p = discovery_path(&dir.0, 5319);
    write_discovery(&p, &d()).expect("write");
    assert!(!prune_stale_discovery(&p, &d(), |_| true));
    assert_eq!(read_discovery(&p), Some(d()));
    assert!(prune_stale_discovery(&p, &d(), |_| false));
    assert_eq!(read_discovery(&p), None);
}

#[test]
fn ts_engine_discovery_pid_alive_this_process_is_alive_a_pid_no_process_holds_is_not() {
    assert!(pid_alive(std::process::id().into()));
    // Above Linux's pid_max, 2^22.
    #[cfg(unix)]
    assert!(!pid_alive((1 << 22) + 7));
}

#[test]
fn ts_engine_discovery_the_dir_is_user_data_when_electron_launched_us_else_dot_omp() {
    let home = Path::new("/home/n");
    assert_eq!(discovery_dir(Some("/tmp/ud"), home), Path::new("/tmp/ud"));
    assert_eq!(discovery_dir(None, home), home.join(".omp"));
    assert_eq!(discovery_dir(Some(""), home), home.join(".omp"));
}

#[test]
fn ts_engine_discovery_the_record_carries_no_token_and_is_owner_only_by_default() {
    let dir = Dir::new();
    let p = nonce_path(&dir.0, 5319);
    write_nonce_record(&p, &d().record, None).expect("write");
    let raw = fs::read_to_string(&p).expect("read");
    assert!(!raw.contains("tok-a"));
    let keys: serde_json::Value = serde_json::from_str(&raw).expect("json");
    let mut keys: Vec<&str> = keys
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "flavor",
            "nonce",
            "pid",
            "port",
            "startedAt",
            "v",
            "version"
        ]
    );
    assert_eq!(read_nonce_record(&p), Some(d().record));
    #[cfg(unix)]
    assert_eq!(mode_of(&p), 0o600);
}

#[cfg(unix)]
#[test]
fn ts_engine_discovery_with_a_group_the_record_is_0640_and_the_token_file_stays_0600() {
    use std::os::unix::fs::MetadataExt as _;
    let dir = Dir::new();
    let gid = fs::metadata(&dir.0).expect("stat").gid();
    let nonce_file = nonce_path(&dir.0.join("shared"), 5319);
    let token_file = discovery_path(&dir.0, 5319);
    write_discovery(&token_file, &d()).expect("write");
    write_nonce_record(&nonce_file, &d().record, Some(gid)).expect("write");
    assert_eq!(mode_of(&nonce_file), 0o640);
    assert_eq!(fs::metadata(&nonce_file).expect("stat").gid(), gid);
    assert_eq!(mode_of(&token_file), 0o600);
    assert_eq!(read_discovery(&token_file), Some(d()));
}

#[cfg(unix)]
#[test]
fn ts_engine_discovery_a_group_the_os_refuses_publishes_nothing() {
    use std::os::unix::fs::MetadataExt as _;
    let dir = Dir::new();
    // Root may chgrp to any group, so there is nothing to refuse.
    if fs::metadata(&dir.0).expect("stat").uid() == 0 {
        return;
    }
    let p = nonce_path(&dir.0, 5319);
    write_nonce_record(&p, &d().record, Some(0)).expect_err("root's group is refused");
    assert_eq!(fs::read_dir(&dir.0).expect("list").count(), 0);
}

#[test]
fn ts_engine_discovery_the_group_resolves_from_a_gid_or_a_name() {
    let dir = Dir::new();
    let groups = dir.0.join("group");
    fs::write(
        &groups,
        "root:x:0:\nlucid-discovery:x:998:lucid-spoke,lucid-spoke-agent\n",
    )
    .expect("write");
    let resolve = |s: Option<&str>| resolve_nonce_group(s, &groups);
    assert_eq!(resolve(None).expect("unset"), None);
    assert_eq!(resolve(Some("  ")).expect("blank"), None);
    assert_eq!(resolve(Some("1234")).expect("gid"), Some(1234));
    assert_eq!(resolve(Some("lucid-discovery")).expect("name"), Some(998));
    let unknown = resolve(Some("lucid-discover")).expect_err("unknown");
    assert!(unknown.to_string().contains("not in"), "{unknown}");
    let unreadable = resolve_nonce_group(Some("lucid-discovery"), &dir.0.join("no-such-file"))
        .expect_err("unreadable");
    assert!(
        unreadable.to_string().contains("cannot read"),
        "{unreadable}"
    );
}

#[test]
fn ts_engine_discovery_a_record_with_a_token_an_extra_or_a_missing_key_is_off_shape() {
    let launch = format!("{{{LAUNCH_JSON}}}");
    assert_eq!(parse_nonce_record(&launch), Some(d().record));
    for raw in [
        raw_with("none", ""),
        format!("{{{LAUNCH_JSON},\"extra\":1}}"),
        launch.replace("\"nonce\":\"nonce-a\",", ""),
        launch.replace("\"v\":1", "\"v\":2"),
    ] {
        assert_eq!(parse_nonce_record(&raw), None, "{raw}");
    }
    let dir = Dir::new();
    write_discovery(&discovery_path(&dir.0, 5319), &d()).expect("write");
    write_nonce_record(
        &nonce_path(&dir.0, 5320),
        &on_port(5320, "2026").record,
        None,
    )
    .expect("write");
    // A token under the nonce name.
    fs::write(nonce_path(&dir.0, 5321), raw_with("port", "5321")).expect("write");
    assert_eq!(ports(&list_nonce_records(&dir.0), |r| r.port), [5320]);
    assert_eq!(ports(&list_discoveries(&dir.0), |d| d.record.port), [5319]);
}

#[test]
fn ts_engine_discovery_the_records_dir_is_the_named_one_else_beside_the_token_file() {
    let home = Path::new("/home/n");
    assert_eq!(
        nonce_dir(Some("/run/lucid-discovery"), Some("/tmp/ud"), home),
        Path::new("/run/lucid-discovery")
    );
    assert_eq!(nonce_dir(None, Some("/tmp/ud"), home), Path::new("/tmp/ud"));
}

/// A one-request HTTP server answering with `body`; returns its port.
fn serve(response: String) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut request = [0_u8; 1024];
        let _ = stream.read(&mut request);
        let _ = stream.write_all(response.as_bytes());
    });
    port
}

fn health(nonce: &str) -> String {
    let body = format!(r#"{{"ok":true,"nonce":"{nonce}"}}"#);
    format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

#[test]
fn ts_engine_discovery_a_controller_client_proves_the_engine_from_the_record_alone() {
    let dir = Dir::new();
    let mut record = d().record;
    record.nonce = "launch-nonce-1".into();
    record.port = serve(health("launch-nonce-1"));
    write_nonce_record(&nonce_path(&dir.0, record.port), &record, None).expect("write");
    let found = list_nonce_records(&dir.0);
    assert!(verify_discovery(&found[0].1));
    record.port = serve(health("someone-else"));
    assert!(!verify_discovery(&record));
}

#[cfg(unix)]
#[test]
fn ts_engine_discovery_a_group_or_world_writable_file_or_world_writable_dir_is_never_listed() {
    let dir = Dir::new();
    let p = discovery_path(&dir.0, 5319);
    write_discovery(&p, &d()).expect("write");
    assert_eq!(list_discoveries(&dir.0).len(), 1);
    mode(&p, 0o666);
    assert_eq!(list_discoveries(&dir.0), []);
    mode(&p, 0o600);
    mode(&dir.0, 0o777);
    assert_eq!(list_discoveries(&dir.0), []);
    // umask 002 makes ~/.omp 0775: still usable, each file is checked.
    mode(&dir.0, 0o775);
    assert_eq!(list_discoveries(&dir.0).len(), 1);
}

#[cfg(unix)]
#[test]
fn ts_engine_discovery_the_trust_check_is_for_token_files_only() {
    let dir = Dir::new();
    write_nonce_record(&nonce_path(&dir.0, 5319), &d().record, None).expect("write");
    mode(&nonce_path(&dir.0, 5319), 0o660);
    mode(&dir.0, 0o777);
    assert_eq!(ports(&list_nonce_records(&dir.0), |r| r.port), [5319]);
    assert_eq!(list_discoveries(&dir.0), []);
    mode(&dir.0, 0o700);
}

#[test]
fn engine_discovery_debug_never_prints_the_token_or_the_nonce() {
    let printed = format!("{:?}", d());
    assert!(
        !printed.contains("tok-a") && !printed.contains("nonce-a"),
        "{printed}"
    );
}

#[test]
fn engine_discovery_a_lone_surrogate_in_a_reply_does_not_lose_the_reply() {
    let body = br#"{"ok":true,"nonce":"n","note":"cut \ud83d"}"#.to_vec();
    assert!(verify_discovery_with("n", || Ok(HealthResponse {
        ok: true,
        body
    })));
}

#[test]
fn engine_discovery_a_reply_that_never_ends_or_is_oversized_is_refused() {
    let mut record = d().record;
    for response in [
        "HTTP/1.1 200 OK\r\nContent-Length: 9999\r\n\r\n{}".to_owned(),
        format!("HTTP/1.1 200 OK\r\n\r\n{}", "x".repeat(70_000)),
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n".to_owned(),
        "garbage".to_owned(),
    ] {
        record.port = serve(response);
        assert!(!verify_discovery(&record));
    }
}

#[cfg(unix)]
#[test]
fn engine_discovery_a_planted_fifo_neither_blocks_nor_lists() {
    let dir = Dir::new();
    let fifo = nonce_path(&dir.0, 1);
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("mkfifo");
    assert!(made.success(), "mkfifo failed");
    assert_eq!(read_nonce_record(&fifo), None);
    assert_eq!(list_nonce_records(&dir.0), []);
}
