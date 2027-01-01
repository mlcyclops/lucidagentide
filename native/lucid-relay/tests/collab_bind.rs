// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// `lucid-relay collab` under a managed policy: a refused bind exits before anything listens (COLLAB-158,
// desktop/collab/relay_server.ts startRelayServer's `authorizeBind` over managed_config.ts authorizeRelayBind).

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

fn policy(name: &str, json: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("collab-bind-{}-{name}.json", std::process::id()));
    std::fs::write(&path, json).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    path
}

fn broker(host: &str, policy: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_lucid-relay"))
        .args(["collab", &format!("--host={host}"), "--port=0"])
        .env("LUCID_MANAGED_CONFIG", policy)
        .env_remove("RELAY_AUTH")
        .env_remove("RELAY_TELEMETRY")
        .env_remove("TLS_CERT")
        .env_remove("TLS_KEY")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Whether the broker said it listens before its stdout ended.
fn listened(child: &mut Child) -> bool {
    BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok).any(|l| l.contains("LUCID collab relay listening on"))
}

#[test]
fn every_refused_bind_exits_with_the_policy_reason_before_listening() {
    let cases = [
        ("off", "127.0.0.1", r#"{"orgName":"Acme","collab":{"allowServe":false}}"#, "hosting a collaboration relay is disabled by Acme"),
        ("unlisted", "0.0.0.0", r#"{"orgName":"Acme","collab":{"allowedBinds":["10.0.0.5:8790"]}}"#, "bind 0.0.0.0:0 is not in the managed relay allowlist (Acme)"),
        ("nolist", "0.0.0.0", r#"{"orgName":"Acme"}"#, "binding the relay to a non-localhost address requires an admin allowlist (Acme)"),
    ];
    for (name, host, json, reason) in cases {
        let file = policy(name, json);
        let mut child = broker(host, &file);
        if listened(&mut child) {
            child.kill().unwrap();
            panic!("{name}: the broker listened on a refused bind");
        }
        let status = child.wait().unwrap();
        let mut stderr = String::new();
        child.stderr.take().unwrap().read_to_string(&mut stderr).unwrap();
        assert_eq!(status.code(), Some(1), "{name}: {stderr}");
        assert_eq!(stderr.trim_end(), format!("[lucid-relay] failed to start: relay bind refused: {reason}"), "{name}");
        std::fs::remove_file(file).unwrap();
    }
}

#[test]
fn a_managed_machine_still_serves_on_loopback() {
    let file = policy("loopback", r#"{"orgName":"Acme"}"#);
    let mut child = broker("127.0.0.1", &file);
    let up = listened(&mut child);
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(up, "the broker did not listen on loopback");
    std::fs::remove_file(file).unwrap();
}
