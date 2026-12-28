// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The bwrap plan, run for real: a program starts inside it, the workspace can be written, and LUCID's own
//! folder, the start folder and a folder outside the plan cannot. Skipped, with the reason printed, on a host
//! where bwrap is missing or cannot build a sandbox.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use lucid_cli::sandbox::{
    Backend, ProfileCaps, ResolveOpts, SandboxCtx, SandboxDecision, SandboxPlan, locate_program,
    resolve_backend, wrap_for_profile,
};

/// An empty folder that is not under `/tmp`, which the plan replaces with an empty one.
fn scratch() -> PathBuf {
    let dir =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("sandbox-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch folder");
    dir.canonicalize().expect("scratch folder")
}

fn run(plan: &SandboxPlan) -> bool {
    Command::new(&plan.cmd)
        .args(&plan.args)
        .envs(plan.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("bwrap starts")
        .success()
}

#[test]
fn the_bwrap_plan_runs_a_program_and_keeps_writes_to_the_workspace() {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let resolution = resolve_backend(&ResolveOpts {
        platform: "linux",
        require_isolation: false,
        locate: &|bin| locate_program(bin, &path, "/nonexistent", "/nonexistent", "linux"),
        probe: None,
        inner_program: None,
    });
    if !matches!(&resolution, Ok(r) if matches!(r.backend, Backend::Bwrap(_))) {
        eprintln!(
            "skipped: bwrap is not on PATH or cannot build a sandbox on this host ({resolution:?})"
        );
        return;
    }
    let root = scratch();
    let path = |rel: &str| {
        let p = root.join(rel);
        std::fs::create_dir_all(&p).expect("folder");
        p.to_string_lossy().into_owned()
    };
    let ctx = SandboxCtx {
        workspace: path("ws"),
        start_folder: Some(path("home/start")),
        home: path("home"),
        proxy: None,
        install_roots: vec![path("home/lucid")],
        read_only: vec![path("home/tools/bin")],
        hidden: vec![format!("{}/secret", path("home"))],
    };
    std::fs::write(&ctx.hidden[0], "secret").expect("write");
    std::fs::write(format!("{}/open", ctx.home), "open").expect("write");
    let outside = path("outside");
    let plan = |argv: &[&str]| {
        let argv: Vec<String> = argv.iter().map(|s| (*s).to_owned()).collect();
        match wrap_for_profile(&argv, ProfileCaps::TRUSTED_LOCAL, &ctx, &resolution) {
            SandboxDecision::Spawn {
                plan,
                isolated: true,
                disclosed: false,
            } => plan,
            other => panic!("not an isolated start: {other:?}"),
        }
    };
    let write = |folder: &str| {
        let file = format!("{folder}/written");
        let ok = run(&plan(&["/bin/sh", "-c", "echo x > \"$1\"", "sh", &file]));
        (ok, Path::new(&file).exists())
    };
    assert!(
        plan(&["/bin/true"]).cmd.starts_with('/'),
        "bwrap by absolute path"
    );
    assert!(run(&plan(&["/bin/true"])), "/bin/true inside the plan");
    let read = |file: &str, text: &str| run(&plan(&["/bin/grep", "-q", text, file]));
    assert!(
        read(&format!("{}/open", ctx.home), "open"),
        "a file under home"
    );
    assert!(!read(&ctx.hidden[0], "secret"), "a hidden file under home");
    assert_eq!(
        write(&ctx.read_only[0]),
        (false, false),
        "a folder the caller keeps read-only"
    );
    assert_eq!(
        write(&format!("{}/tools", ctx.home)),
        (true, true),
        "the folder above it"
    );
    assert!(!run(&plan(&["/bin/false"])), "the program's exit code");
    assert_eq!(write(&ctx.workspace), (true, true), "the workspace");
    assert_eq!(write(&ctx.home), (true, true), "the home folder");
    assert_eq!(write(&outside), (false, false), "a folder outside the plan");
    assert_eq!(
        write(&ctx.install_roots[0]),
        (false, false),
        "LUCID's own folder"
    );
    assert_eq!(
        write(&format!("{}/start", ctx.home)),
        (false, false),
        "the start folder"
    );
    // The program starts in the start folder.
    let pwd = plan(&[
        "/bin/sh",
        "-c",
        "test \"$(pwd)\" = \"$1\"",
        "sh",
        &format!("{}/start", ctx.home),
    ]);
    assert!(run(&pwd), "the working folder");
    // Without a proxy there is no network: /proc/net/dev has one line per interface, and only loopback is there.
    let links = plan(&[
        "/bin/sh",
        "-c",
        "test \"$(grep : /proc/net/dev | tr -d ' ' | cut -d: -f1)\" = lo",
    ]);
    assert!(run(&links), "no network interface but loopback");
    let _ = std::fs::remove_dir_all(&root);
}
