// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_hyperframes (see tests/differential.rs).
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;

use lucid_media::creator_hyperframes::*;
use serde_json::{Value, json};

fn cases<'a>(f: &'a Value, name: &str) -> &'a Vec<Value> {
    f["creator_hyperframes"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases {name}"))
}

pub(super) fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|s| s.as_str().expect("a string").to_string())
        .collect()
}

struct Files(BTreeMap<String, String>);

impl RenderFiles for Files {
    fn exists(&self, path: &str) -> bool {
        self.0.contains_key(path)
    }
    fn read_text(&mut self, path: &str, _max: u64) -> io::Result<String> {
        Ok(self.0.get(path).cloned().unwrap_or_default())
    }
    fn read_bytes(&mut self, _path: &str, _max: u64) -> io::Result<Vec<u8>> {
        Ok(Vec::new())
    }
    fn file_size(&mut self, _path: &str) -> io::Result<u64> {
        Ok(1)
    }
    fn list_dir(&mut self, _dir: &str) -> io::Result<Vec<DirEntry>> {
        Ok(Vec::new())
    }
}

fn plan(input: &Value) -> Result<HyperframesPlan, String> {
    let prefix = strings(&input["prefixArgs"]);
    let roots = strings(&input["roots"]);
    plan_hyperframes_render(&HyperframesPlanInput {
        declared: declared(input, &prefix),
        project_dir: input["projectDir"].as_str().expect("a dir"),
        out_path: input["outPath"].as_str().expect("a path"),
        format: input["format"].as_str(),
        quality: input["quality"].as_str(),
        roots: &roots,
    })
}

fn declared<'a>(input: &'a Value, prefix: &'a [String]) -> HyperframesDeclared<'a> {
    HyperframesDeclared {
        exe: input["exe"].as_str().expect("an exe"),
        prefix_args: prefix,
    }
}

pub(super) fn run(f: &Value) {
    for case in cases(f, "plan") {
        let got = match plan(&case["input"]) {
            Ok(p) => json!({"ok": true, "plan": {
                "lintArgv": p.lint_argv, "renderArgv": p.render_argv, "projectDir": p.project_dir,
                "outPath": p.out_path, "format": p.format, "mime": p.mime(),
            }}),
            Err(error) => json!({"ok": false, "error": error}),
        };
        assert_eq!(got, case["output"], "plan {}", case["input"]);
    }
    for case in cases(f, "version") {
        let prefix = strings(&case["input"]["prefixArgs"]);
        let got = match hyperframes_version_argv(&declared(&case["input"], &prefix)) {
            Ok(argv) => json!({"ok": true, "argv": argv}),
            Err(error) => json!({"ok": false, "error": error}),
        };
        assert_eq!(got, case["output"], "version {}", case["input"]);
    }
    for case in cases(f, "refs") {
        let got = find_external_refs(case["input"].as_str().expect("html"));
        assert_eq!(json!(got), case["output"], "refs {}", case["input"]);
    }
    for case in cases(f, "env") {
        let base: Vec<(OsString, OsString)> = case["input"]
            .as_object()
            .expect("an env")
            .iter()
            .map(|(k, v)| (k.into(), v.as_str().expect("a string").into()))
            .collect();
        let got: BTreeMap<&str, String> = hyperframes_env(&base)
            .into_iter()
            .map(|(k, v)| (k, v.into_string().expect("utf-8")))
            .collect();
        assert_eq!(json!(got), case["output"], "env");
    }
    let base = json!({"exe": "/usr/bin/node", "prefixArgs": ["/hf/cli.js"], "projectDir": "/p/promo", "outPath": "/o/r.mp4"});
    let good = plan(&base).expect("a plan");
    for case in cases(f, "preflight") {
        let files = case["input"]["files"].as_object().expect("files");
        let mut files = Files(
            files
                .iter()
                .map(|(k, v)| (k.clone(), v.as_str().expect("text").to_string()))
                .collect(),
        );
        let locked = case["input"]["locked"].as_bool().expect("locked");
        let got = match preflight_hyperframes(&mut files, &good, "/usr/bin/node", locked) {
            Ok(note) => json!({"ok": true, "note": note}),
            Err(r) => json!({"ok": false, "stage": r.stage, "error": r.error}),
        };
        assert_eq!(got, case["output"], "preflight {}", case["input"]);
    }
}
