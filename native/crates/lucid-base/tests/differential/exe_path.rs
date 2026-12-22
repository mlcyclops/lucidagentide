// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

#![cfg_attr(
    unix,
    expect(
        clippy::as_conversions,
        reason = "test fixture numbers and indices are small and exact"
    )
)]
#![expect(
    clippy::assert_is_empty,
    reason = "the TS asserts emptiness directly (toEqual([]) / toBe(0)); kept 1:1 in the port test"
)]
#![cfg_attr(
    unix,
    expect(
        clippy::cast_possible_truncation,
        reason = "test fixture numbers and indices are small and exact"
    )
)]
#![cfg_attr(
    unix,
    expect(
        clippy::unnecessary_wraps,
        reason = "test helper keeps the Result shape of the API it stubs"
    )
)]
#![expect(
    clippy::unwrap_used,
    reason = "test code: a panic is the assertion, fixtures are known-good"
)]

use std::collections::HashMap;

use lucid_base::exe_path::{
    PathEnv, absolute_program, env_value, find_on_path, is_fully_qualified, path_env_from,
    powershell_exe, program_path, require_program, system_shell, system_tool, system32_exe,
};
use serde_json::{Value, json};

fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

fn env_of(v: &Value) -> HashMap<String, String> {
    v.as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), s(v).to_string()))
        .collect()
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| s(x).to_string())
        .collect()
}

fn res<E: std::fmt::Display>(r: Result<String, E>) -> Value {
    match r {
        Ok(p) => json!({ "ok": p }),
        Err(e) => json!({ "err": e.to_string() }),
    }
}

/// Runs `f` with an `is_exec` that answers from `exists` and records each probe as "platform|path".
fn probed<T>(
    exists: &[String],
    f: impl FnOnce(&mut dyn FnMut(&str, &str) -> bool) -> T,
) -> (T, Vec<String>) {
    let mut seen = Vec::new();
    let mut is_exec = |p: &str, platform: &str| {
        seen.push(format!("{platform}|{p}"));
        exists.iter().any(|e| e == p)
    };
    let out = f(&mut is_exec);
    (out, seen)
}

#[cfg(unix)]
fn is_executable_case(input: &Value) -> Value {
    use std::os::unix::fs::PermissionsExt;
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lucid-diff-exe-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(s(&input["name"]));
    match s(&input["kind"]) {
        "file" => {
            std::fs::write(&p, "x").unwrap();
            let mode = input["mode"].as_u64().unwrap() as u32;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        "dir" => std::fs::create_dir(&p).unwrap(),
        _ => {}
    }
    let out = lucid_base::exe_path::is_executable(p.to_str().unwrap(), s(&input["platform"]));
    let _ = std::fs::remove_dir_all(&dir);
    json!(out)
}

fn run(f: &str, input: &Value) -> Option<Value> {
    Some(match f {
        "isFullyQualified" => json!(is_fully_qualified(s(&input[0]), s(&input[1]))),
        "envValue" => json!(env_value(&env_of(&input[0]), s(&input[1]))),
        "pathEnvFrom" => {
            let r = path_env_from(&env_of(&input[0]), s(&input[1]));
            json!({ "platform": r.platform, "path": r.path, "pathExt": r.path_ext })
        }
        "findOnPath" => {
            let e = &input["env"];
            let pe = PathEnv {
                platform: s(&e["platform"]).to_string(),
                path: s(&e["path"]).to_string(),
                path_ext: e["pathExt"].as_str().map(str::to_string),
            };
            let (result, seen) = probed(&strs(&input["exists"]), |is_exec| {
                find_on_path(s(&input["bin"]), &pe, is_exec)
            });
            json!({ "result": result, "probed": seen })
        }
        "systemShell" => json!(system_shell(input[0].as_str(), input[1].as_str())),
        "system32Exe" => json!(system32_exe(s(&input[0]), &env_of(&input[1]))),
        "powershellExe" => json!(powershell_exe(&env_of(input))),
        "programPath" | "requireProgram" | "absoluteProgram" | "systemTool" => {
            let bin = s(&input["bin"]);
            let env = env_of(&input["env"]);
            let plat = s(&input["platform"]);
            let (result, seen) = probed(&strs(&input["exists"]), |is_exec| match f {
                "programPath" => json!(program_path(bin, &env, plat, is_exec)),
                "requireProgram" => res(require_program(bin, &env, plat, is_exec)),
                "absoluteProgram" => res(absolute_program(bin, &env, plat, is_exec)),
                _ => res(system_tool(bin, &env, plat, is_exec)),
            });
            json!({ "result": result, "probed": seen })
        }
        #[cfg(unix)]
        "isExecutable" => is_executable_case(input),
        // The isExecutable cases pin POSIX mode bits; they do not apply on other hosts.
        #[cfg(not(unix))]
        "isExecutable" => return None,
        other => panic!("unknown fn {other}"),
    })
}

#[test]
fn diff_exe_path() {
    let fx = super::common::fixture();
    let cases = fx["exe_path"].as_array().expect("exe_path cases");
    assert!(!cases.is_empty());
    let mut failures = Vec::new();
    for c in cases {
        let f = s(&c["fn"]);
        let Some(got) = run(f, &c["input"]) else {
            continue;
        };
        if got != c["output"] {
            failures.push(format!("{f}({}) = {got}, TS = {}", c["input"], c["output"]));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
