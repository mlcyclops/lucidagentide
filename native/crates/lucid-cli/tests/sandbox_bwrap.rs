// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The bwrap plan, run for real: a program starts inside it, the workspace can be written, and LUCID's own
//! folder, the start folder and a folder outside the plan cannot. Skipped, with the reason printed, on a host
//! where bwrap is missing or cannot build a sandbox, except with `CI` set, where they fail.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use lucid_cli::repo::Env;
use lucid_cli::sandbox::{
    Backend, ProfileCaps, ResolveOpts, SandboxCtx, SandboxDecision, SandboxPlan,
    daemon::{Cover, Daemons},
    locate_program, resolve_backend, wrap_for_profile,
};

/// An empty folder that is not under `/tmp`, which the plan replaces with an empty one.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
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

/// The host's bubblewrap, or `None`, with the reason printed, where there is none that works and `CI` is not set.
#[expect(clippy::print_stderr, reason = "a skipped test says why")]
fn bwrap() -> Option<lucid_cli::sandbox::BackendResolution> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let resolution = resolve_backend(&ResolveOpts {
        platform: "linux",
        require_isolation: false,
        locate: &|bin| locate_program(bin, &path, "/nonexistent", "/nonexistent", "linux"),
        probe: None,
        inner_program: None,
    });
    if matches!(&resolution, Ok(r) if matches!(r.backend, Backend::Bwrap(_))) {
        return Some(resolution);
    }
    assert!(
        std::env::var_os("CI").is_none(),
        "no sandbox can be built on this CI machine ({resolution:?})"
    );
    eprintln!(
        "skipped: bwrap is not on PATH or cannot build a sandbox on this host ({resolution:?})"
    );
    None
}

// With the home folder under /tmp, the program inside it starts, and no other folder under /tmp is there, also not
// one the caller asks to keep read-only or one a link in the home folder leads to.
#[test]
fn a_home_folder_under_tmp_shows_nothing_else_of_tmp() {
    use std::os::unix::fs::PermissionsExt;
    let Some(resolution) = bwrap() else { return };
    let root = PathBuf::from(format!("/tmp/lucid-cli-bwrap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for dir in ["home/bin", "sibling", "kept", "ws"] {
        std::fs::create_dir_all(root.join(dir)).expect("folder");
    }
    let at = |rel: &str| root.join(rel).to_string_lossy().into_owned();
    // The program builds the path itself: a path among the arguments is mounted, on both sides.
    std::fs::write(
        at("home/bin/omp"),
        "#!/bin/sh\nexec cat \"${0%/home/bin/omp}/$1\"\n",
    )
    .expect("write");
    std::fs::set_permissions(at("home/bin/omp"), std::fs::Permissions::from_mode(0o755))
        .expect("executable");
    std::fs::write(at("sibling/secret"), "secret").expect("write");
    std::fs::write(at("kept/secret"), "secret").expect("write");
    std::os::unix::fs::symlink(at("sibling"), at("home/link")).expect("link");
    let ctx = SandboxCtx {
        workspace: at("ws"),
        start_folder: None,
        home: at("home"),
        proxy: None,
        install_roots: Vec::new(),
        read_only: vec![at("kept"), at("home/link")],
        hidden: Vec::new(),
        daemons: Daemons::default(),
        daemon_dir: None,
    };
    let omp = |file: &str| {
        let argv = [at("home/bin/omp"), file.to_owned()];
        match wrap_for_profile(&argv, ProfileCaps::TRUSTED_LOCAL, &ctx, &resolution) {
            SandboxDecision::Spawn {
                plan,
                isolated: true,
                ..
            } => run(&plan),
            other => panic!("not an isolated start: {other:?}"),
        }
    };
    assert!(omp("home/bin/omp"), "the program starts and reads a file");
    for file in ["sibling/secret", "kept/secret"] {
        assert!(!omp(file), "{file} is there");
    }
    let _ = std::fs::remove_dir_all(&root);
}

// The folder of the program is a link out of the home folder, and the program there a link to a third folder: only
// that third one is shown, as in the TypeScript, so the program is not found by its name.
#[test]
fn a_program_folder_linked_out_of_the_home_folder_is_not_shown() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let Some(resolution) = bwrap() else { return };
    let root = scratch("linked-out");
    for dir in ["home", "disk/bin", "other", "ws"] {
        std::fs::create_dir_all(root.join(dir)).expect("folder");
    }
    let at = |rel: &str| root.join(rel).to_string_lossy().into_owned();
    std::fs::write(at("other/omp"), "#!/bin/sh\nexit 0\n").expect("write");
    std::fs::set_permissions(at("other/omp"), std::fs::Permissions::from_mode(0o755))
        .expect("executable");
    symlink(at("other/omp"), at("disk/bin/omp")).expect("link");
    symlink(at("disk/bin"), at("home/bin")).expect("link");
    let ctx = SandboxCtx {
        workspace: at("ws"),
        start_folder: None,
        home: at("home"),
        proxy: None,
        install_roots: Vec::new(),
        read_only: Vec::new(),
        hidden: Vec::new(),
        daemons: Daemons::default(),
        daemon_dir: None,
    };
    for (program, starts) in [("home/bin/omp", false), ("other/omp", true)] {
        let argv = [at(program)];
        match wrap_for_profile(&argv, ProfileCaps::TRUSTED_LOCAL, &ctx, &resolution) {
            SandboxDecision::Spawn {
                plan,
                isolated: true,
                ..
            } => {
                assert!(!plan.args.contains(&at("disk/bin")), "{:?}", plan.args);
                assert_eq!(run(&plan), starts, "{program}");
            }
            other => panic!("not an isolated start: {other:?}"),
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

// The user's daemon folders are empty private folders inside the sandbox, at every name they have, and the
// folders above them keep their place and name.
#[test]
fn the_users_daemon_folders_are_hidden_and_their_parents_keep_their_place() {
    use std::os::unix::fs::symlink;
    let Some(resolution) = bwrap() else { return };
    let root = scratch("daemons");
    let at = |rel: &str| root.join(rel).to_string_lossy().into_owned();
    for dir in ["disk/u", "ws"] {
        std::fs::create_dir_all(root.join(dir)).expect("folder");
    }
    symlink(at("disk/u"), at("link")).expect("link");
    // The home folder by its real name and through a link, each with a workspace beside it and as the workspace.
    for home in [at("disk/u"), at("link")] {
        for workspace in [at("ws"), home.clone()] {
            let ctx = daemons_of(&home, &workspace, &Env::new());
            let token = format!("{home}/.omp/run/daemon/token");
            std::fs::write(&token, "host").expect("token");
            let sh = |script: &str| shell(&resolution, &ctx, script, &[]);
            let case = format!("home {home}, workspace {workspace}");
            assert!(sh(&format!("test -d '{home}/.omp/run/daemon'")), "{case}");
            assert!(!sh(&format!("cat '{token}'")), "read: {case}");
            let own = format!("echo mine > '{token}' && grep -q mine '{token}'");
            assert!(sh(&own), "its own: {case}");
            let now = std::fs::read_to_string(&token).expect("token");
            assert_eq!(now, "host", "{case}");
            for folder in [
                ".omp/run/daemon",
                ".omp/run/daemons",
                ".omp/run/collab-hosts",
                ".omp/run",
                ".omp",
            ] {
                let moved = sh(&format!("mv '{home}/{folder}' '{home}/moved'"));
                assert!(!moved, "{folder} is renamed: {case}");
            }
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// Whether the shell line `script` succeeds in the sandbox of a start with `ctx`. `more`: arguments of the
/// start after the script, whose paths the plan mounts.
fn shell(
    resolution: &lucid_cli::sandbox::BackendResolution,
    ctx: &SandboxCtx,
    script: &str,
    more: &[&str],
) -> bool {
    let argv: Vec<String> = ["/bin/sh", "-c", script, "sh"]
        .iter()
        .chain(more)
        .map(|s| (*s).to_owned())
        .collect();
    match wrap_for_profile(&argv, ProfileCaps::TRUSTED_LOCAL, ctx, resolution) {
        SandboxDecision::Spawn {
            plan,
            isolated: true,
            ..
        } => run(&plan),
        other => panic!("not an isolated start: {other:?}"),
    }
}

/// The context of a start with the home folder `home` and the variables `env`, after the launcher's own step.
fn daemons_of(home: &str, workspace: &str, env: &Env) -> SandboxCtx {
    let daemons = Daemons::find(env, home);
    assert_eq!(daemons.prepare(Cover::Bwrap), None, "Linux: none");
    SandboxCtx {
        workspace: workspace.to_owned(),
        start_folder: None,
        home: home.to_owned(),
        proxy: None,
        install_roots: Vec::new(),
        read_only: Vec::new(),
        hidden: Vec::new(),
        daemons,
        daemon_dir: None,
    }
}

// The user's daemon folder is not read through a second name of the home folder that a path of the start brings
// in, nor through a workspace that is a link to it.
#[test]
fn the_daemon_folder_is_hidden_by_way_of_a_second_name_and_a_linked_workspace() {
    use std::os::unix::fs::symlink;
    let Some(resolution) = bwrap() else { return };
    let root = scratch("daemon-ways");
    let at = |rel: &str| root.join(rel).to_string_lossy().into_owned();
    for dir in ["disk/u/.omp/run/daemon", "ws"] {
        std::fs::create_dir_all(root.join(dir)).expect("folder");
    }
    let home = at("disk/u");
    std::fs::write(at("disk/u/.omp/run/daemon/token"), "host").expect("token");
    symlink(at("disk"), at("second")).expect("link");
    symlink(at("disk/u/.omp/run/daemon"), at("to-daemon")).expect("link");

    let ctx = daemons_of(&home, &at("ws"), &Env::new());
    // The path among the arguments mounts the folder above the home folder under its second name.
    let notes = at("second/notes.md");
    let there = format!("test -d '{}'", at("second/u/.omp/run/daemon"));
    assert!(shell(&resolution, &ctx, &there, &[&notes]), "shown");
    let read = format!("grep -q host '{}'", at("second/u/.omp/run/daemon/token"));
    assert!(!shell(&resolution, &ctx, &read, &[&notes]), "second name");

    let linked = daemons_of(&home, &at("to-daemon"), &Env::new());
    let through = format!("grep -q host '{}'", at("to-daemon/token"));
    assert!(
        !shell(&resolution, &linked, &through, &[]),
        "the linked workspace"
    );
    let _ = std::fs::remove_dir_all(&root);
}

// A root that only the user's env file names is hidden whole, so a token the host's daemon makes there after the
// session started is not read either.
#[test]
fn a_root_an_env_file_names_is_hidden_also_from_a_token_made_after_the_start() {
    let Some(resolution) = bwrap() else { return };
    let root = scratch("daemon-env-file");
    let at = |rel: &str| root.join(rel).to_string_lossy().into_owned();
    let (home, workspace) = (at("home"), at("ws"));
    for dir in [&home, &workspace] {
        std::fs::create_dir_all(dir).expect("folder");
    }
    std::fs::write(at("home/.env"), "PI_CONFIG_DIR=.pi\n").expect("env file");
    let ctx = daemons_of(&home, &workspace, &Env::new());
    let token = at("home/.pi/run/daemon/token");
    // The session says it is up, waits for the host, then looks.
    let script = format!(
        "touch '{workspace}/up'; while [ ! -e '{workspace}/made' ]; do sleep 0.02; done; test -d '{home}/.pi/run/daemon' && ! test -e '{token}'"
    );
    std::thread::scope(|scope| {
        let session = scope.spawn(|| shell(&resolution, &ctx, &script, &[]));
        while !Path::new(&at("ws/up")).exists() && !session.is_finished() {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::fs::write(&token, "host").expect("token");
        std::fs::write(at("ws/made"), "").expect("mark");
        assert!(session.join().expect("session"), "the token is seen");
    });
    let _ = std::fs::remove_dir_all(&root);
}

// A variable that puts the daemon outside the hidden folders starts nothing; one that names its usual place
// starts.
#[test]
fn a_daemon_folder_elsewhere_is_refused() {
    let Some(resolution) = bwrap() else { return };
    let root = scratch("daemon-elsewhere");
    let at = |rel: &str| root.join(rel).to_string_lossy().into_owned();
    let (home, workspace) = (at("home"), at("ws"));
    for dir in [&home, &workspace] {
        std::fs::create_dir_all(dir).expect("folder");
    }
    let decide = |dir: String| {
        let env = Env::from([("OMP_DAEMON_DIR".to_owned(), dir)]);
        let ctx = daemons_of(&home, &workspace, &env);
        let argv = ["/bin/true".to_owned()];
        wrap_for_profile(&argv, ProfileCaps::TRUSTED_LOCAL, &ctx, &resolution)
    };
    let elsewhere = at("home/custom");
    match decide(elsewhere.clone()) {
        SandboxDecision::Refuse { reason } => assert!(
            reason.starts_with(&format!(
                "OMP_DAEMON_DIR sets omp's daemon folder to {elsewhere},"
            )),
            "{reason}"
        ),
        other => panic!("not a refusal: {other:?}"),
    }
    let usual = decide(at("home/.omp/run/daemon"));
    assert!(matches!(usual, SandboxDecision::Spawn { .. }), "{usual:?}");
    let _ = std::fs::remove_dir_all(&root);
}

// Under bubblewrap the folder of the sessions' own is on no list, so a daemon told to use one below it starts
// nothing, whether the environment or an env file says so: the token there is not read.
#[test]
fn a_daemon_told_to_use_a_folder_below_the_sessions_own_is_refused() {
    let Some(resolution) = bwrap() else { return };
    let root = scratch("daemon-told");
    let at = |rel: &str| root.join(rel).to_string_lossy().into_owned();
    let (home, workspace) = (at("home"), at("ws"));
    let theirs = at("home/.omp/run/contained/x");
    for dir in [&theirs, &workspace] {
        std::fs::create_dir_all(dir).expect("folder");
    }
    let token = format!("{theirs}/token");
    std::fs::write(&token, "host").expect("token");
    let decide = |env: &Env| {
        let ctx = daemons_of(&home, &workspace, env);
        let argv = ["/bin/cat".to_owned(), token.clone()];
        wrap_for_profile(&argv, ProfileCaps::TRUSTED_LOCAL, &ctx, &resolution)
    };
    let refused = |env: &Env, source: &str| match decide(env) {
        SandboxDecision::Refuse { reason } => assert!(
            reason.starts_with(&format!(
                "OMP_DAEMON_DIR sets omp's daemon folder to {theirs},"
            )),
            "{source}: {reason}"
        ),
        other => panic!("{source}: not a refusal: {other:?}"),
    };
    refused(
        &Env::from([("OMP_DAEMON_DIR".to_owned(), theirs.clone())]),
        "environment",
    );
    std::fs::write(at("home/.omp/.env"), format!("OMP_DAEMON_DIR={theirs}\n")).expect("env file");
    refused(&Env::new(), "env file");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_bwrap_plan_runs_a_program_and_keeps_writes_to_the_workspace() {
    let Some(resolution) = bwrap() else { return };
    let root = scratch("sandbox");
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
        daemons: Daemons::default(),
        daemon_dir: None,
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
