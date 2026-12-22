// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

#![expect(
    clippy::assert_is_empty,
    reason = "the TS asserts emptiness directly (toEqual([]) / toBe(0)); kept 1:1 in the port test"
)]
#![expect(
    clippy::fn_params_excessive_bools,
    reason = "test helper mirrors the TS flag parameters"
)]
#![expect(
    clippy::unwrap_used,
    reason = "test code: a panic is the assertion, fixtures are known-good"
)]

use lucid_base::repo_root::{
    KEYSTONE, RepoCandidateInput, RepoResolution, gate_refusal, repo_candidates, resolve_repo,
};
use serde_json::{Value, json};

// node:path stand-ins for the injected join/dirname, exact for the fixture inputs (absolute paths with
// "..", ".", duplicate separators, a drive letter on win32).
fn normalize(parts: &[&str], win: bool) -> String {
    let sep = if win { "\\" } else { "/" };
    let joined = parts
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(sep);
    let is_sep = |c: char| c == '/' || (win && c == '\\');
    let absolute = joined.starts_with(is_sep);
    let mut out: Vec<&str> = Vec::new();
    for seg in joined.split(is_sep) {
        match seg {
            "" | "." => {}
            ".." => {
                if matches!(out.last(), Some(s) if *s != ".." && !s.ends_with(':')) {
                    out.pop();
                } else if !absolute {
                    out.push("..");
                }
            }
            s => out.push(s),
        }
    }
    let body = out.join(sep);
    if absolute {
        format!("{sep}{body}")
    } else {
        body
    }
}

fn posix_join(parts: &[&str]) -> String {
    normalize(parts, false)
}

fn win32_join(parts: &[&str]) -> String {
    normalize(parts, true)
}

fn dirname(p: &str, seps: &[char]) -> String {
    match p.rfind(seps) {
        Some(0) => p[..1].to_string(),
        Some(i) => p[..i].to_string(),
        None => ".".into(),
    }
}

fn posix_dirname(p: &str) -> String {
    dirname(p, &['/'])
}

fn win32_dirname(p: &str) -> String {
    dirname(p, &['/', '\\'])
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect()
}

fn input_of(c: &Value) -> RepoCandidateInput {
    let win = c["flavor"] == "win32";
    RepoCandidateInput {
        source_dir: c["sourceDir"].as_str().unwrap().to_string(),
        exec_path: c["execPath"].as_str().unwrap().to_string(),
        join: if win { win32_join } else { posix_join },
        dirname: if win { win32_dirname } else { posix_dirname },
    }
}

fn enc(r: &RepoResolution) -> Value {
    json!({ "root": r.root, "proven": r.proven, "rejected": r.rejected })
}

fn run(f: &str, input: &Value) -> Value {
    match f {
        "KEYSTONE" => json!(KEYSTONE),
        "repoCandidates" => json!(repo_candidates(&input_of(input))),
        "resolveRepo" => {
            let ok = strs(&input["ok"]);
            let throws = strs(&input["throws"]);
            let mut probed = Vec::new();
            let r = resolve_repo(&input_of(input), |p: &str| {
                probed.push(p.to_string());
                if throws.iter().any(|t| t == p) {
                    Err(std::io::Error::other("EPERM"))
                } else {
                    Ok(ok.iter().any(|o| o == p))
                }
            });
            json!({ "resolution": enc(&r), "probed": probed })
        }
        "gateRefusal" => json!(gate_refusal(&RepoResolution {
            root: input["root"].as_str().unwrap().to_string(),
            proven: input["proven"].as_bool().unwrap(),
            rejected: strs(&input["rejected"]),
        })),
        other => panic!("unknown fn {other}"),
    }
}

#[test]
fn diff_repo_root() {
    let fx = super::common::fixture();
    let cases = fx["repo_root"].as_array().expect("repo_root cases");
    assert!(!cases.is_empty());
    let mut failures = Vec::new();
    for c in cases {
        let f = c["fn"].as_str().unwrap();
        let got = run(f, &c["input"]);
        if got != c["output"] {
            failures.push(format!("{f}({}) = {got}, TS = {}", c["input"], c["output"]));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
