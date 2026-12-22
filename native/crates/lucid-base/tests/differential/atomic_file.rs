// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

#![expect(
    clippy::as_conversions,
    reason = "test fixture numbers and indices are small and exact"
)]
#![expect(
    clippy::assert_is_empty,
    reason = "the TS asserts emptiness directly (toEqual([]) / toBe(0)); kept 1:1 in the port test"
)]
#![expect(
    clippy::cast_possible_truncation,
    reason = "test fixture numbers and indices are small and exact"
)]
#![expect(
    clippy::unwrap_used,
    reason = "test code: a panic is the assertion, fixtures are known-good"
)]
#![cfg(unix)]

use lucid_base::atomic_file::{RETRYABLE, err_code, with_retry, write_atomic_with};
use serde_json::{Value, json};
use std::io;
use std::path::Path;

/// Errno numbers shared by Linux and macOS for the codes the fixture uses.
fn os_error(code: &str) -> io::Error {
    let n = match code {
        "none" => return io::Error::other("boom"),
        "EPERM" => 1,
        "ENOENT" => 2,
        "EACCES" => 13,
        "EBUSY" => 16,
        "EEXIST" => 17,
        "EXDEV" => 18,
        other => panic!("no errno for {other}"),
    };
    io::Error::from_raw_os_error(n)
}

fn retry_case(seq: &[Value]) -> Value {
    let mut calls = 0usize;
    let r = with_retry(|| {
        let step = seq.get(calls).and_then(Value::as_str);
        calls += 1;
        match step {
            Some(code) => Err(os_error(code)),
            None => Ok(calls),
        }
    });
    match r {
        Ok(v) => json!({ "calls": calls, "ok": true, "value": v, "code": null }),
        Err(e) => json!({ "calls": calls, "ok": false, "value": null, "code": err_code(&e) }),
    }
}

fn write_case(root: &Path, input: &Value, i: usize) -> Value {
    use std::os::unix::fs::PermissionsExt;
    let dir = root.join(format!("c{i}"));
    std::fs::create_dir_all(&dir).unwrap();
    let target = if input["missingDir"].as_bool().unwrap() {
        dir.join("missing").join("target.txt")
    } else {
        dir.join("target.txt")
    };
    if let Some(pre) = input["preexisting"].as_str() {
        std::fs::write(&target, pre).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    let data: Vec<u8> = match input.get("bytes") {
        Some(b) => b
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_u64().unwrap() as u8)
            .collect(),
        None => input["text"].as_str().unwrap().as_bytes().to_vec(),
    };
    let fails: Vec<&str> = input["renameFails"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let mut rename_calls = 0usize;
    let r = write_atomic_with(&target, &data, |from, to| {
        let step = fails.get(rename_calls).copied();
        rename_calls += 1;
        match step {
            Some(code) => Err(os_error(code)),
            None => std::fs::rename(from, to),
        }
    });
    let (ok, code, size) = match &r {
        Ok(st) => (true, Value::Null, json!(st.size)),
        Err(e) => (false, json!(err_code(e)), Value::Null),
    };
    let content = std::fs::read(&target).ok();
    let mode = std::fs::metadata(&target)
        .ok()
        .map(|m| format!("{:o}", m.permissions().mode() & 0o777));
    let leftovers = std::fs::read_dir(&dir)
        .unwrap()
        .filter(|e| e.as_ref().unwrap().file_name() != "target.txt")
        .count();
    json!({
        "ok": ok,
        "code": code,
        "size": size,
        "renameCalls": rename_calls,
        "content": content,
        "mode": mode,
        "leftovers": leftovers,
    })
}

#[test]
fn diff_atomic_file() {
    let fx = super::common::fixture();
    let cases = fx["atomic_file"].as_array().expect("atomic_file cases");
    assert!(!cases.is_empty());
    let root = std::env::temp_dir().join(format!("lucid-base-diff-atomic-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut writes = 0usize;
    for c in cases {
        let input = &c["input"];
        let got = match c["fn"].as_str().unwrap() {
            "RETRYABLE" => json!(RETRYABLE),
            "withRetry" => retry_case(input.as_array().unwrap()),
            "writeAtomic" => {
                writes += 1;
                write_case(&root, input, writes - 1)
            }
            other => panic!("unknown fn {other}"),
        };
        assert_eq!(got, c["output"], "{}({input})", c["fn"]);
    }
    std::fs::remove_dir_all(&root).unwrap();
}
