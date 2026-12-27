// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A folder with everything a start of omp needs and a scripted omp in it. Used by the tests of
//! `lucid-models` and of `lucid-session`.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use lucid_base::exe_path::{is_executable, program_path};
use lucid_base::repo_root::RepoResolution;
use lucid_models::omp_start::{
    Base, ConfigOverlays, Environment, Launch, Models, Redact, Session, TESTED_BUN,
};
use serde_json::{Value, json};

pub(crate) fn repo() -> PathBuf {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    fs::canonicalize(here.join("../../..")).expect("repo")
}

/// The Bun of `PATH`, or the one named by `LUCID_TEST_BUN`: by its own file, not a shim of a version
/// manager, and one LUCID starts.
pub(crate) fn bun() -> String {
    static BUN: LazyLock<String> = LazyLock::new(|| {
        let env: HashMap<String, String> = std::env::vars().collect();
        let named = env.get("LUCID_TEST_BUN").cloned();
        let bun = named.or_else(|| program_path("bun", &env, "linux", is_executable));
        let bun = bun.expect("bun is on PATH");
        let said = Command::new(&bun)
            .args(["-p", "process.execPath + ' ' + Bun.version"])
            .output();
        let said = String::from_utf8(said.expect("bun runs").stdout).expect("UTF-8");
        let (path, version) = said.trim().rsplit_once(' ').expect("a path and a version");
        assert!(
            TESTED_BUN.contains(&version),
            "Bun {version} is on PATH; put {TESTED_BUN:?} there or name it in LUCID_TEST_BUN"
        );
        path.to_owned()
    });
    BUN.clone()
}

pub(crate) fn text(path: &Path) -> String {
    path.to_str().expect("UTF-8 path").to_owned()
}

/// The script of the omp in `root`.
pub(crate) fn script(root: &Path) -> PathBuf {
    root.join("omp/dist/cli.js")
}

/// Put an omp package in `root` that follows `steps` (`harness/mcp/testing/fake_acp_steps.ts`), and
/// the settings files of a start. A start with `--version` is noted in `probed`.
pub(crate) fn stand_in(root: &Path, steps: &Value) {
    for dir in ["home/.omp/agent", "ws", "signals", "settings", "omp/dist"] {
        fs::create_dir_all(root.join(dir)).expect("folder");
    }
    let at = |name: &str| text(&root.join(name));
    fs::write(at("steps.json"), steps.to_string()).expect("steps");
    let env = json!({
        "FAKE_ACP_MODE": "steps",
        "FAKE_ACP_STEPS": at("steps.json"),
        "FAKE_ACP_TRACE": at("trace"),
        "FAKE_ACP_DIR": at("signals"),
    });
    let agent = json!(text(&repo().join("harness/mcp/testing/fake_acp_agent.ts")));
    let (probed, seen) = (json!(at("probed")), json!(at("variables")));
    let omp = format!(
        "#!/usr/bin/env bun\nconst {{ writeFileSync }} = require('node:fs');\n\
         if (process.argv.includes('--version')) {{ writeFileSync({probed}, process.cwd()); process.exit(0); }}\n\
         writeFileSync({seen}, JSON.stringify(process.env));\n\
         Object.assign(process.env, {env});\nawait import({agent});\n",
    );
    fs::write(script(root), omp).expect("omp");
    package(root, "19.6.0");
    for overlay in OVERLAYS {
        fs::write(root.join("settings").join(overlay), "{}\n").expect("overlay");
    }
}

/// Say which version the omp in `root` is.
pub(crate) fn package(root: &Path, version: &str) {
    let package =
        json!({ "name": "@oh-my-pi/pi-coding-agent", "version": version, "type": "module" });
    fs::write(root.join("omp/package.json"), package.to_string()).expect("package");
}

pub(crate) const OVERLAYS: [&str; 5] = [
    "lucid-judgment.yml",
    "lucid-model-roles.yml",
    "lucid-result-window.yml",
    "lucid-per-call-model.yml",
    "lucid-shopping.json",
];

/// A complete start of the omp in `root`.
pub(crate) fn launch(root: &Path, session: Session) -> Launch {
    let overlay = |n: usize| root.join("settings").join(OVERLAYS[n]);
    let user = [
        ("HOME", text(&root.join("home"))),
        ("PATH", std::env::var("PATH").expect("PATH")),
    ];
    Launch {
        base: Base {
            bun: bun(),
            own_folder: root.join("own"),
            repo: RepoResolution {
                root: text(&repo()),
                proven: true,
                rejected: vec![],
            },
            environment: Environment {
                user: user.map(|(name, value)| (name.to_owned(), value)).into(),
                only: None,
                keys: BTreeMap::new(),
                lucid: BTreeMap::new(),
            },
        },
        omp: text(&script(root)),
        session,
        models: Models::Free,
        overlays: ConfigOverlays {
            judgment: overlay(0),
            model_roles: overlay(1),
            result_window: overlay(2),
            per_call_model: overlay(3),
            skills: overlay(4),
        },
        workspace: text(&root.join("ws")),
        model: "p/chat".into(),
        identity: "<host>".into(),
        identity_source: "workstation".into(),
        judge_local_providers: vec![],
        judge_bans: vec![],
        redact: Redact::Nothing {
            reason: "the test has no vault".into(),
        },
        windows_hide: true,
        max_cost_cents: None,
    }
}
