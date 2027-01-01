// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What refuses starts no child, on every system.

use std::cell::Cell;

use super::{Host, run_rpc};
use crate::repo::{Env, repo_root};
use crate::sandbox::win_grants::WindowsGrants;
use crate::sandbox::{Backend, BackendResolution, Resolved};
use crate::signals::Ended;

/// `--mode rpc` with these answers: the exit code, what was said, and how many programs were started. The omp
/// is this test program, which is there on every system and is never run.
fn start(
    repo: &str,
    scanner: &Result<(), String>,
    sandbox: &BackendResolution,
) -> (i32, String, u32) {
    let scratch = std::env::temp_dir().join(format!(
        "lucid-cli-refusals-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let text = |name: &str| scratch.join(name).to_string_lossy().into_owned();
    let (home, data, cwd) = (text("home"), text("data"), text("work"));
    std::fs::create_dir_all(&cwd).expect("scratch folder");
    let omp = std::env::current_exe().expect("this program");
    let env = Env::from([(
        "LUCID_OMP_ONLY".to_owned(),
        omp.to_string_lossy().into_owned(),
    )]);
    let started = Cell::new(0);
    let host = Host {
        repo,
        home: &home,
        cwd: &cwd,
        data_root: Some(&data),
        probe: &|_| scanner.clone(),
        attach: &|_, _| Ok(None),
        watch: &|| {},
        sandbox: &|_| sandbox.clone(),
        proxy: &|| None,
        grants: &|_| Ok(WindowsGrants::default()),
        boots: &|_| Ok(()),
        spawn: &|_| {
            started.set(started.get() + 1);
            Ok(Ended::Code(0))
        },
    };
    let mut err = Vec::new();
    let args = ["--mode".to_owned(), "rpc".to_owned()];
    let code = run_rpc(&args, env, &host, &mut err);
    let _ = std::fs::remove_dir_all(&scratch);
    (
        code,
        String::from_utf8_lossy(&err).into_owned(),
        started.get(),
    )
}

#[test]
fn a_missing_gate_a_silent_scanner_and_required_isolation_start_nothing() {
    let repo = repo_root().expect("repo root");
    let passthrough = Ok(Resolved {
        backend: Backend::Noop,
        disclosed: true,
        required: false,
        fallback: Vec::new(),
    });
    // With nothing wrong the one start happens, so a count of none below means something.
    let (code, err, started) = start(repo, &Ok(()), &passthrough);
    assert_eq!((code, started), (0, 1), "{err}");

    let empty = std::env::temp_dir().join("lucid-cli-no-such-repo");
    let (code, err, started) = start(&empty.to_string_lossy(), &Ok(()), &passthrough);
    assert_eq!((code, started), (1, 0), "{err}");

    let silent = Err("no answer".to_owned());
    let (code, err, started) = start(repo, &silent, &passthrough);
    assert_eq!((code, started), (1, 0), "{err}");
    assert!(err.contains("no answer"), "{err}");

    let required = Err("isolation is required".to_owned());
    let (code, err, started) = start(repo, &Ok(()), &required);
    assert_eq!((code, started), (1, 0), "{err}");
    assert!(err.contains("isolation is required"), "{err}");
}
