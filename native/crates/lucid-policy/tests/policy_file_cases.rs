// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Which policy source applies, how a policy file is read and what one that cannot be used means (ADR-0844), written
//! as data in the case file the TypeScript tests read (`native/fixtures/policy_cases/README.md`). Port of the shared
//! cases in `desktop/policy_file.test.ts`; `policy_file.rs` holds the rest of it.

use std::path::{Path, PathBuf};

use lucid_policy::egress_policy::{EgressStore, EgressVerdict, clamp_egress, egress_verdict};
use lucid_policy::exec_policy::{
    ExecOpts, ExecStore, ExecVerdict, clamp_exec, classify_command, exec_verdict,
};
use lucid_policy::json::Value;
use lucid_policy::managed_config::*;

const CASES: &str = include_str!("../../../fixtures/policy_cases/policy_file.json");
const REPEATED: &str = include_str!("../../../fixtures/policy_cases/repeated_keys.json");
const CAP: usize = 64 << 20;
const PLAIN: &str = r#"{"orgName":"Example Corp"}"#;

fn deep() -> String {
    format!("{{\"a\":{}{}}}", "[".repeat(100_000), "]".repeat(100_000))
}

fn base64(text: &str) -> Vec<u8> {
    let digit = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        _ => 63,
    };
    let mut out = Vec::new();
    for group in text.trim_end_matches('=').as_bytes().chunks(4) {
        let bits = group
            .iter()
            .chain(std::iter::repeat_n(&b'A', 4 - group.len()))
            .fold(0_u32, |n, c| (n << 6) | u32::from(digit(*c)));
        out.extend_from_slice(&bits.to_be_bytes()[1..group.len()]);
    }
    out
}

/// Puts the source at `path`; false when this machine cannot set up the case.
fn place(path: &Path, source: &Value) -> bool {
    let text = |key: &str| source.get(key).and_then(Value::as_str);
    let mut mode = 0o644;
    let body = if let Some(t) = text("text") {
        t.as_bytes().to_vec()
    } else if let Some(b) = text("base64") {
        base64(b)
    } else {
        match text("state") {
            None => return true,
            Some("directory") => {
                std::fs::create_dir(path).expect("a folder");
                return true;
            }
            Some("too_large") => {
                let mut body = PLAIN.as_bytes().to_vec();
                body.resize(CAP + 1, b' ');
                body
            }
            Some("too_deep") => deep().into_bytes(),
            Some("unreadable") => {
                mode = 0o000;
                PLAIN.into()
            }
            Some("writable_by_others") => {
                mode = 0o666;
                PLAIN.into()
            }
            Some(other) => panic!("unknown state {other}"),
        }
    };
    std::fs::write(path, body).expect("write the source");
    set_mode(path, mode);
    // Root reads a file without a read bit.
    mode != 0o000 || std::fs::File::open(path).is_err()
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
}

#[cfg(not(unix))]
fn set_mode(_: &Path, _: u32) {}

fn registry(source: &Value) -> GroupPolicy {
    let text = |key: &str| source.get(key).and_then(Value::as_str);
    match (text("text"), text("state")) {
        (Some(t), _) => GroupPolicy::Text(t.to_owned()),
        (None, Some("too_deep")) => {
            GroupPolicy::Text(format!("k\r\n    Json    REG_SZ    {}\r\n", deep()))
        }
        (None, Some(_)) => GroupPolicy::Unusable,
        (None, None) => GroupPolicy::Absent,
    }
}

/// Every gate refuses, asks or is locked: the ones that do not.
#[expect(clippy::too_many_lines, reason = "one line per gate")]
fn not_strictest(mc: Option<&ManagedConfig>) -> Vec<&'static str> {
    let Some(c) = mc else {
        return vec!["no policy"];
    };
    let exec = clamp_exec(
        &ExecStore {
            danger_mode: true,
            allow_programs: vec!["npm".into(), "make".into()],
            ..ExecStore::default()
        },
        c.exec_policy().as_ref(),
    );
    let programs = ["ls", "npm install", "make build", "cargo build"]
        .iter()
        .all(|cmd| {
            let cls = classify_command(cmd);
            let opts = |unattended, turn_allowed| ExecOpts {
                unattended,
                turn_allowed,
            };
            exec_verdict(&exec, &cls, opts(false, true)) == ExecVerdict::Prompt
                && exec_verdict(&exec, &cls, opts(true, false)) == ExecVerdict::Block
        });
    let egress = clamp_egress(
        &EgressStore {
            danger_mode: true,
            allow_hosts: vec!["docs.example.com".into()],
            ..EgressStore::default()
        },
        c.egress_policy().as_ref(),
    );
    let jobs = managed_jobs_policy(mc);
    let folders = managed_sandbox_folders(mc);
    let locks = managed_locks(mc);
    let attribution = ["user@example.com", "a@b"]
        .iter()
        .any(|e| email_domain_allowed(e, mc));
    [
        ("exec danger", !danger_mode_allowed(DangerKind::Exec, mc)),
        (
            "egress danger",
            !danger_mode_allowed(DangerKind::Egress, mc),
        ),
        ("isolation", managed_require_isolation(mc)),
        ("fips", managed_require_fips(mc)),
        ("asksage", managed_asksage_only(mc)),
        ("model", !model_allowed("example/some-model", mc)),
        (
            "loopback bind",
            authorize_relay_bind("127.0.0.1", 8790, mc).is_err(),
        ),
        (
            "network bind",
            authorize_relay_bind("10.0.0.5", 8790, mc).is_err(),
        ),
        (
            "connect",
            authorize_relay_connect("wss://relay.example.com", mc).is_err(),
        ),
        (
            "sandbox",
            managed_sandbox_locks_on(mc) && managed_sandbox_folders_locked(mc),
        ),
        ("folders", folders == SandboxFolders::default()),
        ("attachments", !managed_attachment_policy(mc).enabled),
        (
            "browser relay",
            managed_browser_relay(mc).mode == BrowserRelayMode::Off,
        ),
        (
            "jobs",
            !jobs.enabled
                && !jobs.allow_external_wake
                && jobs.max_auto_tier == Some(RiskTier::T0)
                && jobs.max_armed == Some(0)
                && jobs.lock
                && !job_auto_allowed(mc),
        ),
        ("lanes", managed_fleet_max_lanes(mc) == Some(0)),
        ("update", resolve_update_policy(mc) == UpdatePolicy::Managed),
        (
            "locks",
            locks.exec && locks.egress && locks.r#loop && locks.models && locks.collab,
        ),
        ("loop tier", c.loop_max_auto_tier() == Some(RiskTier::T0)),
        (
            "roots",
            managed_workspace_roots(mc).is_some_and(|r| !r.is_empty()),
        ),
        ("email", !attribution && !skip_allowed(mc)),
        ("programs", programs),
        (
            "hosts",
            egress_verdict(&egress, "https://docs.example.com/") == EgressVerdict::Prompt,
        ),
        (
            "agent names",
            c.get(&["features", "agentNames"]).and_then(Value::as_bool) == Some(false),
        ),
    ]
    .into_iter()
    .filter_map(|(gate, holds)| (!holds).then_some(gate))
    .collect()
}

/// The settings `want` names, where null means the setting is absent.
fn settings_differ(got: Option<&Value>, want: &Value) -> bool {
    match want {
        Value::Null => got.is_some(),
        Value::Object(m) => m
            .iter()
            .any(|(k, w)| settings_differ(got.and_then(|g| g.get(k)), w)),
        w => got != Some(w),
    }
}

fn problem(case: &Value, dir: &Path) -> Option<String> {
    let at = |key: &str| case.get(key).filter(|v| **v != Value::Null);
    let machine = dir.join("machine.json");
    let variable = dir.join("variable.json");
    for (path, key) in [(&machine, "machine"), (&variable, "variable")] {
        if let Some(source) = at(key)
            && !place(path, source)
        {
            return None;
        }
    }
    let loaded = load_policy_with(
        &PolicySources {
            machine: machine.clone(),
            variable: at("variable").map(|_| variable.clone()),
            registry: at("registry").map_or(GroupPolicy::Absent, registry),
        },
        &|_, _| None,
    );
    let key = PathBuf::from(GPO_KEY);
    let path = match at("path").and_then(Value::as_str) {
        Some("machine") => Some(machine),
        Some("variable") => Some(variable.clone()),
        Some(_) => Some(key),
        None => None,
    };
    let config = loaded.policy.config();
    let wrong = match at("expect") {
        None => (loaded.policy != Policy::Unmanaged).then(|| "not unmanaged".to_owned()),
        Some(Value::String(_)) => match &loaded.policy {
            Policy::Unusable { source, reason } => {
                let open = not_strictest(config);
                let named = path
                    .as_ref()
                    .map_or(source.to_string_lossy().starts_with(GPO_KEY), |p| {
                        p == source
                    });
                (!open.is_empty() || !named || reason.is_empty())
                    .then(|| format!("{} {reason:?} open: {open:?}", source.display()))
            }
            other => Some(format!("{other:?}")),
        },
        Some(want) => (!matches!(loaded.policy, Policy::Managed(_))
            || settings_differ(config.cloned().map(Value::from).as_ref(), want)
            || (path.is_some() && loaded.path != path))
            .then(|| format!("{loaded:?}")),
    };
    let ignored = at("ignoredVariable").map(|_| variable);
    wrong.or_else(|| {
        (loaded.ignored_variable != ignored)
            .then(|| format!("ignored {:?}", loaded.ignored_variable))
    })
}

#[test]
fn the_copy_equals_the_shared_case_file_where_both_exist() {
    let shared = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../desktop/fixtures/policy_cases/policy_file.json");
    match std::fs::read_to_string(shared) {
        Ok(text) => assert!(text == CASES, "the copy of policy_file.json differs"),
        Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::NotFound, "{e}"),
    }
}

#[test]
fn every_policy_file_case() {
    run(CASES, "policy-file");
}

/// A setting written twice makes its source unusable, at every level and in every source.
#[test]
fn every_repeated_key_case() {
    run(REPEATED, "repeated-keys");
}

fn run(cases: &str, name: &str) {
    let cases = Value::parse(cases).expect("the case file parses");
    let cases = cases.as_array().expect("a list");
    assert!(!cases.is_empty(), "no cases");
    let root = std::env::temp_dir().join(format!("lucid-{name}-{}", std::process::id()));
    let failed: Vec<String> = cases
        .iter()
        .filter_map(|case| {
            let id = case.get("id").and_then(Value::as_str).expect("id");
            if cfg!(not(unix)) && (id.ends_with("unreadable") || id.ends_with("writable-by-others"))
            {
                return None; // file modes mean nothing there
            }
            let dir = root.join(id);
            std::fs::create_dir_all(&dir).expect("temp dir");
            let wrong = problem(case, &dir);
            for name in ["machine.json", "variable.json"] {
                let _ = std::fs::remove_file(dir.join(name));
            }
            wrong.map(|w| format!("{id}: {w}"))
        })
        .collect();
    std::fs::remove_dir_all(&root).expect("cleanup");
    assert!(
        failed.is_empty(),
        "{} of {} failed\n{}",
        failed.len(),
        cases.len(),
        failed.join("\n")
    );
}
