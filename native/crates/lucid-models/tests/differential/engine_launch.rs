// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential cases from `diff/cases_engine_launch.ts`. `exists` is the list of paths that exist; out records the
//! result and every path the function probed, in call order.
use std::cell::RefCell;

use lucid_models::engine_launch::*;
use serde_json::{Value, json};

fn s(v: &Value) -> &str {
    v.as_str().expect("string input")
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .expect("string array")
        .iter()
        .map(|x| s(x).to_string())
        .collect()
}

pub(crate) fn run(fx: &Value) {
    for (i, c) in fx["engine_exe_name"]
        .as_array()
        .expect("engine_exe_name cases")
        .iter()
        .enumerate()
    {
        let got = json!(engine_exe_name(s(&c["in"])));
        assert_eq!(got, c["out"], "engine_exe_name case {i}: in {}", c["in"]);
    }
    for (i, c) in fx["engine_desktop_dir"]
        .as_array()
        .expect("engine_desktop_dir cases")
        .iter()
        .enumerate()
    {
        let i_ = &c["in"];
        let present = strs(&i_["exists"]);
        let probes = RefCell::new(Vec::<String>::new());
        let exists = |p: &str| {
            probes.borrow_mut().push(p.to_string());
            present.iter().any(|x| x == p)
        };
        let result = engine_desktop_dir(s(&i_["importMetaDir"]), s(&i_["execPath"]), &exists);
        let got = json!({ "result": result, "probes": probes.into_inner() });
        assert_eq!(got, c["out"], "engine_desktop_dir case {i}: in {i_}");
    }
    for (i, c) in fx["resolve_engine_spawn"]
        .as_array()
        .expect("resolve_engine_spawn cases")
        .iter()
        .enumerate()
    {
        let i_ = &c["in"];
        let present = strs(&i_["exists"]);
        let probes = RefCell::new(Vec::<String>::new());
        let exists = |p: &str| {
            probes.borrow_mut().push(p.to_string());
            present.iter().any(|x| x == p)
        };
        let r = resolve_engine_spawn(&EngineSpawnOpts {
            packaged: i_["packaged"].as_bool().expect("packaged"),
            repo_root: s(&i_["repoRoot"]),
            bun: s(&i_["bun"]),
            exists: &exists,
            platform: s(&i_["platform"]),
        });
        let got = json!({
            "result": { "cmd": r.cmd, "args": r.args, "compiled": r.compiled },
            "probes": probes.into_inner(),
        });
        assert_eq!(got, c["out"], "resolve_engine_spawn case {i}: in {i_}");
    }
}
