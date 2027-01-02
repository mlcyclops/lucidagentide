// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The bwrap plan, run for real: a program starts inside it, the workspace can be written, and LUCID's own
//! folder, the start folder and a folder outside the plan cannot; the folder of the engines' token files is
//! covered for the whole run. Skipped, with the reason printed, on a host where bwrap is missing or cannot build a
//! sandbox, except with `CI` set, where they fail.
#![cfg(target_os = "linux")]

#[path = "../../lucid-base/tests/support/exec_file.rs"]
mod exec_file;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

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

/// Every entry below `dir`, with the text of each file.
fn tree(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut all = Vec::new();
    for entry in std::fs::read_dir(dir).expect("folder") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            all.extend(tree(&path));
            all.push((path, String::new()));
        } else {
            let text = std::fs::read_to_string(&path).expect("text");
            all.push((path, text));
        }
    }
    all.sort();
    all
}

/// A script that says it runs, waits until the host has published, then tries to read and change the engine
/// folder at both `engines`, and to rename each of `keep` while writing in it. It prints what worked.
fn engine_probe(workspace: &str, engines: [&str; 2], keep: &[String]) -> String {
    let [one, other] = engines;
    let keep = keep.join("' '");
    format!(
        r#"
ws='{workspace}'
: > "$ws/started"
n=0
until [ -e "$ws/published" ]; do n=$((n+1)); [ $n -gt 2000 ] && exit 3; sleep 0.01; done
try() {{ "$@" >/dev/null 2>&1 && echo "worked: $*"; }}
for engine in '{one}' '{other}'; do
  [ -n "$(ls -A "$engine" 2>/dev/null)" ] && echo "worked: ls $engine"
  try cat "$engine/key/new"
  try cat "$engine/key/replaced"
  try touch "$engine/made"
  try mkdir "$engine/made"
  try ln -s "$ws/started" "$engine/made"
  try ln "$ws/started" "$engine/made"
  try cp "$ws/started" "$engine/made"
  try rm "$engine/key/replaced"
  try mv "$engine/key" "$engine/moved"
  try ln "$engine/key/new" "$ws/taken"
  try mv "$engine" "$engine.moved"
  try rm -r "$engine"
done
for folder in '{keep}'; do
  : > "$folder/.probe" || echo "not writable: $folder"
  rm -f "$folder/.probe"
  try mv "$folder" "$folder.moved"
done
echo done
"#
    )
}

/// Waits for `marker`, which `child` makes.
fn wait_for(marker: &Path, child: &mut std::process::Child) {
    let end = Instant::now() + Duration::from_secs(20);
    while !marker.exists() {
        let ended = child.try_wait().expect("wait");
        assert!(
            ended.is_none() && Instant::now() < end,
            "no {}: {ended:?}",
            marker.display()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A start of `workspace` with the home folder `home` and nothing else to keep from the program.
fn engine_ctx(workspace: String, home: String) -> SandboxCtx {
    SandboxCtx {
        workspace,
        start_folder: None,
        home,
        proxy: None,
        install_roots: Vec::new(),
        read_only: Vec::new(),
        hidden: Vec::new(),
        engine_files: None,
        daemons: Daemons::default(),
        daemon_dir: None,
        windows: lucid_cli::sandbox::win_grants::WindowsGrants::default(),
    }
}

/// Starts [`engine_probe`] with the home folder `home`, which really is `real`, writes token files while it runs,
/// and checks that it reached none of them. `keep` are the folders that keep their names. `link` leads to `disk`.
fn nothing_is_reached(
    resolution: &lucid_cli::sandbox::BackendResolution,
    name: &str,
    [home, real, workspace]: [&str; 3],
    keep: &[&str],
) {
    let there_before = name != "no folder before the start";
    let root = scratch("engine-folder");
    for dir in ["disk", "ws", real, workspace] {
        std::fs::create_dir_all(root.join(dir)).expect("folder");
    }
    std::os::unix::fs::symlink(root.join("disk"), root.join("link")).expect("link");
    let at = |rel: &str| root.join(rel).to_string_lossy().into_owned();
    let engine = root.join(real).join(".lucid-engine");
    let key = engine.join("key");
    let old_token = || {
        std::fs::create_dir_all(&key).expect("folder");
        std::fs::write(key.join("replaced"), "old token").expect("write");
    };
    if there_before {
        old_token();
    }
    let ctx = engine_ctx(at(workspace), at(home));
    let engines = [home, real].map(|home| format!("{}/.lucid-engine", at(home)));
    let keep: Vec<String> = keep.iter().map(|rel| at(rel)).collect();
    let script = engine_probe(&ctx.workspace, [&engines[0], &engines[1]], &keep);
    let argv = ["/bin/sh", "-c", &script].map(str::to_owned);
    let plan = match wrap_for_profile(&argv, ProfileCaps::TRUSTED_LOCAL, &ctx, resolution) {
        SandboxDecision::Spawn {
            plan,
            isolated: true,
            ..
        } => plan,
        other => panic!("not an isolated start: {other:?}"),
    };
    let mut child = Command::new(&plan.cmd)
        .args(&plan.args)
        .envs(plan.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("bwrap starts");
    let workspace = root.join(workspace);
    wait_for(&workspace.join("started"), &mut child);
    if !there_before {
        old_token();
    }
    std::fs::write(key.join("new"), "new token").expect("write");
    std::fs::write(key.join("replaced.tmp"), "next token").expect("write");
    std::fs::rename(key.join("replaced.tmp"), key.join("replaced")).expect("rename");
    let published = tree(&engine);
    std::fs::write(workspace.join("published"), "").expect("marker");
    let out = child.wait_with_output().expect("wait");
    let said = String::from_utf8_lossy(&out.stdout);
    let errors = String::from_utf8_lossy(&out.stderr);
    assert_eq!(said, "done\n", "{name}: {errors}");
    assert_eq!(tree(&engine), published, "{name}");
    assert!(!workspace.join("taken").exists(), "{name}");
    let _ = std::fs::remove_dir_all(&root);
}

// Token files written while a contained program runs, new ones and ones renamed over old ones, are not there for
// it, and it can make, change and remove nothing in the engine folder, nor rename it or a folder on the way to it.
// A link into the engine folder is no workspace.
#[test]
fn a_running_program_reaches_nothing_in_the_engine_folder() {
    let Some(resolution) = bwrap() else { return };
    let check = |name: &str, folders: [&str; 3], keep: &[&str]| {
        nothing_is_reached(&resolution, name, folders, keep);
    };
    check("plain", ["home", "home", "ws"], &["home"]);
    check(
        "linked home",
        ["link/home", "disk/home", "ws"],
        &["link/home"],
    );
    check("home as the workspace", ["home", "home", "home"], &["home"]);
    check(
        "workspace above home",
        ["above/a/b/home", "above/a/b/home", "above"],
        &["above/a", "above/a/b", "above/a/b/home"],
    );
    check(
        "workspace above a linked home",
        ["link/home", "disk/home", "disk"],
        &["disk/home", "link/home"],
    );
    check(
        "no folder before the start",
        ["home", "home", "ws"],
        &["home"],
    );

    let root = scratch("engine-link");
    for dir in ["home/.lucid-engine/key", "ws"] {
        std::fs::create_dir_all(root.join(dir)).expect("folder");
    }
    let at = |rel: &str| root.join(rel).to_string_lossy().into_owned();
    std::os::unix::fs::symlink(at("home/.lucid-engine/key"), at("ws/key")).expect("link");
    let ctx = engine_ctx(at("ws/key"), at("home"));
    let argv = ["/bin/true".to_owned()];
    let decision = wrap_for_profile(&argv, ProfileCaps::TRUSTED_LOCAL, &ctx, &resolution);
    assert!(
        matches!(&decision, SandboxDecision::Refuse { reason } if reason.starts_with(&at("ws/key"))),
        "{decision:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

// With the home folder under /tmp, the program inside it starts, and no other folder under /tmp is there, also not
// one the caller asks to keep read-only or one a link in the home folder leads to.
#[test]
fn a_home_folder_under_tmp_shows_nothing_else_of_tmp() {
    let Some(resolution) = bwrap() else { return };
    let root = PathBuf::from(format!("/tmp/lucid-cli-bwrap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for dir in ["home/bin", "sibling", "kept", "ws"] {
        std::fs::create_dir_all(root.join(dir)).expect("folder");
    }
    let at = |rel: &str| root.join(rel).to_string_lossy().into_owned();
    // The program builds the path itself: a path among the arguments is mounted, on both sides.
    exec_file::executable(
        at("home/bin/omp"),
        "#!/bin/sh\nexec cat \"${0%/home/bin/omp}/$1\"\n",
    );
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
        engine_files: None,
        daemons: Daemons::default(),
        daemon_dir: None,
        windows: lucid_cli::sandbox::win_grants::WindowsGrants::default(),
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
    use std::os::unix::fs::symlink;
    let Some(resolution) = bwrap() else { return };
    let root = scratch("linked-out");
    for dir in ["home", "disk/bin", "other", "ws"] {
        std::fs::create_dir_all(root.join(dir)).expect("folder");
    }
    let at = |rel: &str| root.join(rel).to_string_lossy().into_owned();
    exec_file::executable(at("other/omp"), "#!/bin/sh\nexit 0\n");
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
        engine_files: None,
        daemons: Daemons::default(),
        daemon_dir: None,
        windows: lucid_cli::sandbox::win_grants::WindowsGrants::default(),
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

// `inside` is a link to a key folder. Each spelling gives the folder a second name among the mounts of one plan.
#[test]
fn one_folder_spelled_two_ways_has_one_cover() {
    use std::os::unix::fs::symlink;
    let Some(resolution) = bwrap() else { return };
    let spellings: [(&[&str], Option<&str>); 7] = [
        (&["/{at}/inside/x"], None),
        (&["{at}/inside/x", "/{at}/inside/x"], None),
        (&["{at}/./inside/x"], None),
        (&["{at}/inside/x", "{at}/./inside/x"], None),
        (&["{at}/inside/../{key}/x"], None),
        (&["{at}/inside/x", "{at}/inside/../{key}/x"], None),
        (&["{at}/inside/x"], Some("/{at}/inside/")),
    ];
    let name = "0123456789abcdef";
    let mut shown = Vec::new();
    for (n, (args, root_of_lucid)) in spellings.into_iter().enumerate() {
        let root = scratch(&format!("spelled-{n}"));
        let at = root.to_string_lossy().into_owned();
        let spell = |s: &str| s.replace("{at}", &at).replace("{key}", name);
        let key = root.join("home/.lucid-engine").join(name);
        std::fs::create_dir_all(&key).expect("key folder");
        std::fs::create_dir_all(root.join("ws")).expect("folder");
        std::fs::write(key.join("token"), "the-token").expect("token");
        symlink(&key, root.join("inside")).expect("link");
        let mut ctx = daemons_of(&spell("{at}/home"), &spell("{at}/ws"), &Env::new());
        ctx.install_roots = root_of_lucid.map(spell).into_iter().collect();
        let args: Vec<String> = args.iter().copied().map(spell).collect();
        // What the program reads: the token beside each argument, and at the two places the link and `..` lead to.
        let tokens: Vec<String> = args
            .iter()
            .map(|a| format!("{}token", a.trim_end_matches('x')))
            .chain([spell("{at}/inside/token"), spell("{at}/{key}/token")])
            .collect();
        let script = format!("test -z \"$(cat {})\"", tokens.join(" "));
        let more: Vec<&str> = args.iter().map(String::as_str).collect();
        if !shell(&resolution, &ctx, &script, &more) {
            shown.push(n);
        }
        let _ = std::fs::remove_dir_all(&root);
    }
    assert_eq!(shown, Vec::<usize>::new(), "spellings that show a token");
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
        engine_files: None,
        daemons,
        daemon_dir: None,
        windows: lucid_cli::sandbox::win_grants::WindowsGrants::default(),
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
        engine_files: None,
        daemons: Daemons::default(),
        daemon_dir: None,
        windows: lucid_cli::sandbox::win_grants::WindowsGrants::default(),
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
