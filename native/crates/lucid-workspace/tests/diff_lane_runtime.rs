// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Replays fixtures/diff_lane_runtime.json (from diff/cases_lane_runtime.ts, the original
// desktop/lane_runtime.ts) through the Rust port. The install is named by a relative path, so this
// binary changes its working directory: it must stay the only test here. POSIX paths.
#![cfg(unix)]
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
mod common;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use common::{Tmp, replay};
use lucid_workspace::lane_runtime::*;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/diff_lane_runtime.json");
const R: &str = "Apps/Lucid/resources";

fn st(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("not a string: {v}"))
}

fn write(path: &str, body: &str) {
    let p = Path::new(path);
    fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
    fs::write(p, body).expect("write");
}

fn build(install: &Value) {
    let _ = fs::remove_dir_all("Apps");
    let _ = fs::remove_dir_all("data");
    let number = |k: &str| install[k].as_u64().expect("time");
    let mtime = UNIX_EPOCH
        + Duration::new(
            number("mtime"),
            u32::try_from(number("nanos")).expect("nanos"),
        );
    for (rel, size) in install["files"].as_object().expect("files") {
        let path = format!("{R}/{rel}");
        let size = usize::try_from(size.as_u64().expect("size")).expect("size");
        write(&path, &"x".repeat(size));
        fs::File::options()
            .write(true)
            .open(path)
            .and_then(|f| f.set_modified(mtime))
            .expect("mtime");
    }
    if let Some(version) = install["version"].as_str() {
        write(
            &format!("{R}/repo/desktop/package.json"),
            &json!({"version": version}).to_string(),
        );
    }
    fs::create_dir_all(format!("{R}/runtimes")).expect("mkdir");
}

fn tree(dir: &Path, prefix: &str, out: &mut Vec<String>) {
    for e in fs::read_dir(dir)
        .expect("read_dir")
        .map(|e| e.expect("entry"))
    {
        let name = format!("{prefix}{}", e.file_name().to_string_lossy());
        if e.file_type().expect("type").is_dir() {
            tree(&e.path(), &format!("{name}/"), out);
        } else {
            out.push(name);
        }
    }
}

#[test]
fn diff_lane_runtime_copy_key_and_mapping() {
    let top = Tmp::new("lanediff");
    std::env::set_current_dir(top.path()).expect("chdir");
    replay(FIXTURE, "cases", 6, |i| {
        build(&i["install"]);
        let rt = LaneRuntime::new(LaneRuntimeOptions {
            resources: PathBuf::from(R),
            root: PathBuf::from("data/lane-runtime"),
            platform: st(&i["platform"]).to_owned(),
            arch: "x64".into(),
            log: Box::new(|_| {}),
        });
        let dir = rt.prepare().expect("copied");
        let mut files = Vec::new();
        tree(&dir, "", &mut files);
        files.retain(|f| f != ".complete");
        files.sort();
        let overlay = fs::read_to_string(dir.join(PYTHON_OVERLAY)).ok();
        let paths = [
            format!("{R}/repo/node_modules/.bin/omp.exe"),
            format!("{}/repo/a b/c.txt", R.to_uppercase()),
            format!("{R}/repo/bin/lucid.exe"),
            format!("{R}//runtimes/"),
            format!("{R}/"),
            R.to_owned(),
            format!("{R}x/runtimes"),
            format!("{R}/repo/../runtimes"),
            "/usr/bin".to_owned(),
            String::new(),
            ".".to_owned(),
        ];
        let maps: Vec<Value> = paths
            .iter()
            .map(|p| json!({"path": p, "mapped": rt.map_path(p, &dir)}))
            .collect();
        // The venv cases: what each pyvenv.cfg says, in the folder name the generator used.
        let own_venv: Vec<Value> = venv_cases()
            .iter()
            .enumerate()
            .map(|(k, (cfg, name))| {
                let cwd = format!("data/cwd{k}");
                for f in ["bin/python", "Scripts/python.exe"] {
                    write(&format!("{cwd}/{name}/{f}"), "");
                }
                if let Some(cfg) = cfg {
                    write(&format!("{cwd}/{name}/pyvenv.cfg"), cfg);
                }
                let env: BTreeMap<OsString, OsString> = [
                    ("PATH", format!("{R}/runtimes:/bin::")),
                    (
                        "PI_CONFIG_FILES",
                        if k % 3 == 0 { "" } else { "a.yml" }.to_owned(),
                    ),
                    ("CONDA_PREFIX", String::new()),
                    ("X", format!("{R}/runtimes/bun")),
                ]
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect();
                let args = [
                    "-e".to_owned(),
                    format!("{R}/repo/harness/omp/security_extension.ts"),
                ];
                let m = rt.map(
                    &dir,
                    &format!("{R}/runtimes/bun"),
                    &args,
                    &env,
                    Path::new(&cwd),
                );
                let out: serde_json::Map<String, Value> = m
                    .env
                    .iter()
                    .map(|(k, v)| {
                        let v = v.to_string_lossy();
                        (k.to_string_lossy().into_owned(), json!(v))
                    })
                    .collect();
                json!({"cfg": cfg, "dirName": name, "out": out})
            })
            .collect();
        json!({
            "key": rt.key(),
            "dir": dir.to_string_lossy(),
            "files": files,
            "overlay": overlay,
            "maps": maps,
            "ownVenv": own_venv,
        })
    });
}

/// The `venvCases` of the generator, with the folder each used.
fn venv_cases() -> Vec<(Option<String>, &'static str)> {
    [
        None,
        Some(format!("home = {R}/runtimes\n")),
        Some("home=/usr/bin\r\nx = 1\r\n".to_owned()),
        Some(format!("x\n  home   =   {R}/runtimes/python   \n")),
        Some("nothome = /x\n".to_owned()),
        Some(format!("home =\n\n{R}/runtimes\n")),
        Some(format!("HOME = {R}/runtimes\n")),
    ]
    .into_iter()
    .enumerate()
    .map(|(k, cfg)| (cfg, if k % 2 == 1 { "venv" } else { ".venv" }))
    .collect()
}
