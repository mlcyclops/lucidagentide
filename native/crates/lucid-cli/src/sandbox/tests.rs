// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The cases of `harness/runs/sandbox_exec.test.ts` (resolve, bwrap, Seatbelt, wrap), of
//! `harness/runs/sandbox_start_folder.test.ts`, and the plans the TypeScript wrote for fixed inputs
//! (`native/fixtures/lucid-cli/sandbox.json`).
//!
//! bubblewrap and Seatbelt are picked on Linux and macOS only, so a test of their plans, or of the real paths
//! and programs they are made from, is built on Unix only.

use serde_json::Value;

#[cfg(unix)]
use super::daemon::Cover;
use super::daemon::Daemons;
#[cfg(unix)]
use super::lookup::{Asker, out_of_reach, search, system_program};
use super::*;
use crate::repo::Env;

/// An absolute path with nothing there, for a home folder or workspace that does not matter.
#[cfg(unix)]
const NOWHERE: &str = "/nonexistent";

const CONTAINER_LOCAL: ProfileCaps = ProfileCaps {
    can_write: true,
    can_exec: true,
    can_network: false,
};
const READ_ONLY: ProfileCaps = ProfileCaps {
    can_write: false,
    can_exec: false,
    can_network: false,
};
const URL: &str = "http://127.0.0.1:8888";

fn yes(_: &str) -> bool {
    true
}

fn no(_: &str) -> bool {
    false
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

fn argv() -> Vec<String> {
    strings(&["/opt/omp", "acp", "-e", "/repo/gate.ts"])
}

fn ctx() -> SandboxCtx {
    SandboxCtx {
        workspace: "/work/ws".to_owned(),
        start_folder: None,
        home: "/home/u".to_owned(),
        proxy: None,
        install_roots: Vec::new(),
        read_only: Vec::new(),
        hidden: Vec::new(),
        engine_files: None,
        daemons: Daemons::default(),
        daemon_dir: None,
        windows: super::win_grants::WindowsGrants::default(),
    }
}

fn proxy(resolv: Option<&str>) -> SandboxProxy {
    SandboxProxy {
        http_proxy_url: URL.to_owned(),
        resolv_conf_path: resolv.map(str::to_owned),
    }
}

/// Whether a program is on PATH, or works.
type Check<'a> = &'a dyn Fn(&str) -> bool;

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the option of resolveBackend, as the TypeScript tests pass it"
)]
pub(super) fn resolve(
    platform: &str,
    require_isolation: bool,
    which: &dyn Fn(&str) -> bool,
    probe: &dyn Fn(&str) -> bool,
) -> BackendResolution {
    resolve_backend(&ResolveOpts {
        platform,
        require_isolation,
        locate: &|bin| found(which(bin), bin),
        probe: Some(probe),
        inner_program: None,
    })
}

/// A program in `/usr/bin`, or nowhere.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "whether the lookup finds it"
)]
fn found(there: bool, bin: &str) -> Located {
    if there {
        located(&format!("/usr/bin/{bin}"), None)
    } else {
        Located::Missing
    }
}

fn located(path: &str, passed_over: Option<&str>) -> Located {
    Located::At {
        path: path.to_owned(),
        passed_over: passed_over.map(str::to_owned),
    }
}

const BWRAP_BIN: &str = "/usr/bin/bwrap";
const SEATBELT_BIN: &str = "/usr/bin/sandbox-exec";

fn var<'a>(plan: &'a SandboxPlan, name: &str) -> Option<&'a str> {
    plan.env
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// Where `seq` starts in `args`.
fn at(args: &[String], seq: &[&str]) -> Option<usize> {
    args.windows(seq.len())
        .position(|w| w.iter().map(String::as_str).eq(seq.iter().copied()))
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "a resolution, as wrap_for_profile takes one"
)]
fn noop() -> BackendResolution {
    Ok(Resolved {
        backend: Backend::Noop,
        disclosed: true,
        required: false,
        fallback: Vec::new(),
    })
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "a resolution, as wrap_for_profile takes one"
)]
fn bwrap_backend() -> BackendResolution {
    Ok(Resolved {
        backend: Backend::Bwrap(BWRAP_BIN.to_owned()),
        disclosed: false,
        required: false,
        fallback: Vec::new(),
    })
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "a resolution, as wrap_for_profile takes one"
)]
fn contained(backend: Backend) -> BackendResolution {
    Ok(Resolved {
        backend,
        disclosed: false,
        required: false,
        fallback: Vec::new(),
    })
}

// -- backend resolution --

#[test]
fn linux_with_a_working_bwrap_resolves_the_isolating_backend_without_disclosure() {
    let r = resolve("linux", false, &yes, &yes).expect("a backend");
    assert_eq!(r.backend.name(), "bwrap");
    assert!(r.backend.isolates());
    assert!(!r.disclosed);
}

#[test]
fn linux_without_bwrap_or_with_one_that_cannot_run_discloses_the_passthrough() {
    let both: [Check<'_>; 2] = [&no, &yes];
    for which in both {
        let r = resolve("linux", false, which, &no).expect("a backend");
        assert_eq!(r.backend.name(), "noop");
        assert!(!r.backend.isolates());
        assert!(r.disclosed);
    }
}

// The probe needs a program to run inside the sandbox. Without one bubblewrap cannot be tried: that is a refusal,
// not a start without it.
#[test]
fn a_bwrap_that_cannot_be_tried_for_want_of_a_program_to_run_in_it_is_a_refusal() {
    for require_isolation in [false, true] {
        let opts = ResolveOpts {
            platform: "linux",
            require_isolation,
            locate: &|bin| found(bin == "bwrap", bin),
            probe: Some(&yes),
            inner_program: Some(&|| None),
        };
        let reason = resolve_backend(&opts).expect_err("not the passthrough");
        assert!(reason.contains("no `true` program"), "{reason}");
        assert!(reason.contains(BWRAP_BIN), "{reason}");
        assert!(!reason.contains("user namespace"), "{reason}");
        // A relative answer is no program either.
        let relative = ResolveOpts {
            inner_program: Some(&|| Some("true".to_owned())),
            ..opts
        };
        assert!(resolve_backend(&relative).is_err());
        // With one, the probe decides.
        let with = ResolveOpts {
            inner_program: Some(&|| Some("/nix/store/x/bin/true".to_owned())),
            ..opts
        };
        assert_eq!(
            resolve_backend(&with).expect("a backend").backend,
            Backend::Bwrap(BWRAP_BIN.to_owned())
        );
    }
}

// The program that contains the child is the one that was looked up and probed, by its absolute path: a name the
// working folder or a relative PATH entry could answer is never probed and never started.
#[test]
fn the_sandbox_program_is_probed_and_started_by_the_absolute_path_the_lookup_gave() {
    let probed = std::cell::RefCell::new(Vec::new());
    let probe = |bin: &str| {
        probed.borrow_mut().push(bin.to_owned());
        true
    };
    for (platform, bin) in [("linux", BWRAP_BIN), ("darwin", SEATBELT_BIN)] {
        let resolution = resolve(platform, false, &yes, &probe);
        let d = wrap_for_profile(&argv(), ProfileCaps::TRUSTED_LOCAL, &ctx(), &resolution);
        let SandboxDecision::Spawn { plan, .. } = d else {
            panic!("refused: {d:?}");
        };
        assert!(plan.cmd.starts_with('/'), "{}", plan.cmd);
        assert_eq!(plan.cmd, bin);
    }
    assert_eq!(*probed.borrow(), [BWRAP_BIN, SEATBELT_BIN]);
    // A program that is only where a project or an agent can put one is never probed or started, and the start
    // is refused: a start without it would not be contained.
    let answers = [
        located("bwrap", None),
        located("./bwrap", None),
        Located::Untrusted("bin/bwrap".to_owned()),
        Located::Untrusted("/home/u/.local/bin/bwrap".to_owned()),
    ];
    for answer in answers {
        probed.borrow_mut().clear();
        for (platform, require_isolation) in [("linux", false), ("linux", true), ("darwin", false)]
        {
            let opts = ResolveOpts {
                platform,
                require_isolation,
                locate: &|_| answer.clone(),
                probe: Some(&probe),
                inner_program: None,
            };
            let reason = resolve_backend(&opts).expect_err("a refusal");
            assert!(
                reason.contains("refusing rather than starting without"),
                "{reason}"
            );
        }
        assert!(probed.borrow().is_empty(), "probed {:?}", probed.borrow());
    }
}

// A sandbox that does not start is answered with the passthrough only when there was nothing else to start it
// with: the program the TypeScript starts is the first on PATH, and it may be one this program passes over.
#[cfg(unix)]
#[test]
fn a_sandbox_that_does_not_start_while_another_program_was_passed_over_is_a_refusal() {
    let own = "/home/u/.local/bin/own";
    for (platform, program) in [
        ("linux", "bwrap"),
        ("linux", "true"),
        ("darwin", "sandbox-exec"),
    ] {
        for require_isolation in [false, true] {
            let locate =
                |bin: &str| located(&format!("/usr/bin/{bin}"), (bin == program).then_some(own));
            let opts = ResolveOpts {
                platform,
                require_isolation,
                locate: &locate,
                probe: Some(&no),
                inner_program: None,
            };
            let reason = resolve_backend(&opts).expect_err(program);
            assert!(reason.contains(own), "{reason}");
            // The one that is trusted and works is used, whatever was passed over.
            let works = ResolveOpts {
                probe: Some(&yes),
                ..opts
            };
            assert!(
                resolve_backend(&works)
                    .expect("a backend")
                    .backend
                    .isolates()
            );
        }
    }
    // A `true` that is only where it cannot be trusted was passed over too.
    let locate = |bin: &str| match bin {
        "true" => Located::Untrusted(own.to_owned()),
        _ => located(&format!("/usr/bin/{bin}"), None),
    };
    let opts = ResolveOpts {
        platform: "linux",
        require_isolation: false,
        locate: &locate,
        probe: Some(&no),
        inner_program: None,
    };
    assert!(resolve_backend(&opts).expect_err("true").contains(own));
}

/// A folder of this test's own, and a program in a folder of it.
#[cfg(unix)]
struct Folder(std::path::PathBuf);

#[cfg(unix)]
impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("lucid-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("folder");
        Self(dir.canonicalize().expect("real folder"))
    }

    fn path(&self, rel: &str) -> String {
        self.0.join(rel).to_str().expect("utf-8").to_owned()
    }

    fn program(&self, rel: &str, mode: u32) -> String {
        use std::os::unix::fs::PermissionsExt;
        let file = self.path(rel);
        std::fs::create_dir_all(std::path::Path::new(&file).parent().expect("parent"))
            .expect("folder");
        std::fs::write(&file, "#!/bin/sh\n").expect("write");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).expect("mode");
        file
    }
}

#[cfg(unix)]
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// `sh` of /usr/bin stands for a system program: nobody but root can write it.
#[cfg(target_os = "linux")]
#[test]
fn the_sandbox_program_is_taken_only_from_where_the_user_cannot_write_it() {
    use std::os::unix::fs::symlink;
    let root = Folder::new("locate");
    let own = root.program("home/.local/bin/sh", 0o755);
    let bin = root.path("home/.local/bin");
    // A folder of the user's with a link to the system program, and a link to the system folder.
    let shim = root.path("shim");
    std::fs::create_dir_all(&shim).expect("folder");
    symlink("/usr/bin/sh", format!("{shim}/sh")).expect("link");
    symlink("/usr/bin", root.path("system")).expect("link");
    let home = root.path("home");
    let locate = |bin: &str, path: &str| {
        locate_program(bin, std::ffi::OsStr::new(path), &home, NOWHERE, "linux")
    };
    let system = format!("{}/sh", super::folders::real_or("/usr/bin"));
    // The user's own comes first on PATH: it is passed over, and said to be. A link to the system program is no
    // other program.
    assert_eq!(
        locate("sh", &format!("{bin}:{shim}:/usr/bin")),
        located(&system, Some(&own))
    );
    assert_eq!(
        locate("sh", &format!("{shim}:/usr/bin")),
        located(&system, None)
    );
    // One that comes later is never started by the TypeScript either.
    assert_eq!(
        locate("sh", &format!("/usr/bin:{bin}")),
        located(&system, None)
    );
    // A link to the system folder is answered with the folder it leads to, not with the link.
    assert_eq!(locate("sh", &root.path("system")), located(&system, None));
    // Only where the user can write, or only in a relative folder: found, and not to be used.
    for only in [&bin, &shim] {
        assert_eq!(locate("sh", only), Located::Untrusted(format!("{only}/sh")));
    }
    assert!(matches!(
        locate("sh", &format!("relative/none:{bin}")),
        Located::Untrusted(_)
    ));
    assert_eq!(locate("sh", &root.path("nowhere")), Located::Missing);
    assert_eq!(locate("sh", ""), Located::Missing);
    // `true` is looked up again inside the sandbox, which goes on past one it cannot start: a later one counts.
    let later = root.program("later/true", 0o755);
    let found = locate("true", &format!("/usr/bin:{}", root.path("later")));
    assert!(
        matches!(&found, Located::At { passed_over: Some(other), .. } if *other == later),
        "{found:?}"
    );
}

// What `Bun.which` finds is found: a folder reached through a link and `..` is the folder the system says it is,
// and a file this user cannot start is not there.
#[cfg(unix)]
#[test]
fn path_entries_are_read_as_the_system_reads_them() {
    use std::os::unix::fs::symlink;
    let root = Folder::new("entries");
    let file = root.program("x/bin/sh", 0o755);
    std::fs::create_dir_all(root.path("x/sub")).expect("folder");
    std::fs::create_dir_all(root.path("y")).expect("folder");
    symlink(root.path("x/sub"), root.path("y/link")).expect("link");
    let locate =
        |path: String| locate_program("sh", std::ffi::OsStr::new(&path), NOWHERE, NOWHERE, "linux");
    let through = root.path("y/link/../bin");
    assert_eq!(
        locate(through.clone()),
        Located::Untrusted(format!("{through}/sh")),
        "{file}"
    );
    // The owner may not start it, though others may.
    root.program("closed/sh", 0o655);
    assert_eq!(locate(root.path("closed")), Located::Missing);
}

// macOS has `sandbox-exec` in one place. Another one is never started, and never stands for none.
#[cfg(unix)]
#[test]
fn a_sandbox_exec_that_is_elsewhere_is_not_trusted_and_not_missing() {
    let root = Folder::new("seatbelt");
    let other = root.program("bin/sandbox-exec", 0o755);
    let system = root.program("system/sandbox-exec", 0o755);
    let path = std::ffi::OsString::from(root.path("bin"));
    let none = std::ffi::OsString::new();
    let program = "sandbox-exec";
    assert_eq!(
        locate_program(program, &path, "", "", "darwin"),
        if std::path::Path::new(SEATBELT_BIN).exists() {
            located(SEATBELT_BIN, Some(&other))
        } else {
            Located::Untrusted(other.clone())
        }
    );
    let gone = root.path("gone/sandbox-exec");
    assert_eq!(
        system_program(&gone, program, &path),
        Located::Untrusted(other.clone())
    );
    assert_eq!(system_program(&gone, program, &none), Located::Missing);
    assert_eq!(
        system_program(&system, program, &path),
        located(&system, Some(&other))
    );
    assert_eq!(
        system_program(&system, program, &none),
        located(&system, None)
    );
    let resolution = resolve_backend(&ResolveOpts {
        platform: "darwin",
        require_isolation: false,
        locate: &|bin| system_program(&gone, bin, &path),
        probe: Some(&yes),
        inner_program: None,
    });
    assert!(resolution.is_err(), "{resolution:?}");
}

// Root can write whatever root owns: what the sandbox leaves writable is where a child could put a program.
#[cfg(unix)]
#[test]
fn for_root_a_program_in_the_home_folder_or_the_workspace_is_not_trusted() {
    let root = Folder::new("root");
    for folder in ["home", "ws", "system"] {
        root.program(&format!("{folder}/bin/bwrap"), 0o755);
    }
    let (home, ws) = (root.path("home"), root.path("ws"));
    let as_root = Asker {
        euid: 0,
        writable: [&home, &ws],
        owner_and_mode: &|_| Some((0, 0o755)),
    };
    let locate = |folder: &str| {
        let path = std::ffi::OsString::from(root.path(folder));
        search("bwrap", &path, &as_root)
    };
    assert_eq!(
        locate("system/bin"),
        located(&root.path("system/bin/bwrap"), None)
    );
    for folder in ["home/bin", "ws/bin"] {
        assert_eq!(
            locate(folder),
            Located::Untrusted(root.path(&format!("{folder}/bwrap")))
        );
    }
}

// Without both folders it cannot be told what is left writable, so nothing is trusted.
#[cfg(unix)]
#[test]
fn a_home_or_workspace_that_is_not_an_absolute_path_trusts_nothing() {
    let root = Folder::new("unnamed");
    root.program("home/bin/bwrap", 0o755);
    let ws = root.path("ws");
    let path = std::ffi::OsString::from(root.path("home/bin"));
    for euid in [0, 1000] {
        for other in ["", "relative"] {
            for writable in [[other, ws.as_str()], [ws.as_str(), other]] {
                let asker = Asker {
                    euid,
                    writable,
                    owner_and_mode: &|_| Some((0, 0o755)),
                };
                assert_eq!(
                    search("bwrap", &path, &asker),
                    Located::Untrusted(root.path("home/bin/bwrap")),
                    "{euid} {writable:?}"
                );
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn a_file_is_out_of_reach_only_when_it_is_closed_and_not_the_users() {
    // A user: somebody else's, closed to group and others.
    assert!(out_of_reach(0, 0o755, 1000));
    assert!(out_of_reach(65534, 0o755, 1000));
    assert!(
        !out_of_reach(1000, 0o555, 1000),
        "the owner can change the mode"
    );
    assert!(!out_of_reach(0, 0o775, 1000));
    assert!(!out_of_reach(0, 0o757, 1000));
    // Root: its own, closed to group and others.
    assert!(out_of_reach(0, 0o755, 0));
    assert!(!out_of_reach(1000, 0o755, 0));
    assert!(!out_of_reach(0, 0o775, 0));
}

// A socket, a link to nothing and a name with a slash at its end would each be left open without a word.
#[cfg(unix)]
#[test]
fn what_cannot_be_hidden_is_a_refusal() {
    let root = Folder::new("unhideable");
    let file = root.program("key", 0o600);
    let socket = root.path("socket");
    let _bound = std::os::unix::net::UnixListener::bind(&socket).expect("socket");
    std::os::unix::fs::symlink(root.path("nowhere"), root.path("dangling")).expect("link");
    let resolution = resolve("linux", false, &|_| true, &yes);
    let decide = |path: &str| {
        let ctx = SandboxCtx {
            hidden: vec![path.to_owned()],
            ..ctx()
        };
        wrap_for_profile(&argv(), ProfileCaps::TRUSTED_LOCAL, &ctx, &resolution)
    };
    for bad in [
        "key".to_owned(),
        root.path(""),
        format!("{file}/"),
        format!("{file}/."),
        socket,
        root.path("dangling"),
    ] {
        let decision = decide(&bad);
        assert!(
            matches!(decision, SandboxDecision::Refuse { .. }),
            "{bad}: {decision:?}"
        );
    }
    for good in [file, root.path("not-there")] {
        let decision = decide(&good);
        assert!(
            matches!(decision, SandboxDecision::Spawn { .. }),
            "{good}: {decision:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn hidden_files_are_covered_after_every_mount_and_denied_after_every_allow() {
    let root = std::env::temp_dir().join(format!("lucid-cli-hidden-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("folder");
    let file = root.join("key");
    std::fs::write(&file, "x").expect("write");
    let file = file.to_str().expect("utf-8").to_owned();
    let gone = format!("{file}-gone");
    let caps = ProfileCaps::TRUSTED_LOCAL;
    let plain = SandboxCtx {
        start_folder: Some("/work/start".to_owned()),
        proxy: Some(proxy(Some("/run/resolv.conf"))),
        install_roots: strings(&["/home/u/lucid"]),
        home: root.to_str().expect("utf-8").to_owned(),
        ..ctx()
    };
    let hidden = SandboxCtx {
        hidden: vec![file.clone(), gone.clone()],
        ..plain.clone()
    };
    let before = bwrap::wrap(BWRAP_BIN, &argv(), caps, &plain).args;
    let after = bwrap::wrap(BWRAP_BIN, &argv(), caps, &hidden).args;
    let end = before
        .iter()
        .position(|a| a == "--remount-ro")
        .expect("remount");
    // What is added stands right before the last mount option, and nothing else changes.
    let added = after.len() - before.len();
    assert_eq!(after[..end], before[..end]);
    assert_eq!(after[end + added..], before[end..]);
    let covers: Vec<&[String]> = after[end..end + added].chunks(3).collect();
    assert!(
        covers
            .iter()
            .all(|c| c[0] == "--ro-bind" && c[1] == "/dev/null"),
        "{covers:?}"
    );
    assert!(covers.iter().any(|c| c[2] == file), "{covers:?}");
    assert!(
        covers.iter().all(|c| c[2] != gone),
        "a file that is not there: {covers:?}"
    );

    // A file the plan does not show: neither it nor its name is put there.
    let elsewhere = SandboxCtx {
        home: "/nonexistent/home".to_owned(),
        workspace: "/nonexistent/ws".to_owned(),
        ..hidden.clone()
    };
    let args = bwrap::wrap(BWRAP_BIN, &argv(), caps, &elsewhere).args;
    assert!(!args.contains(&file), "{args:?}");

    let plain_profile = seatbelt::profile(&argv(), caps, &plain);
    let profile = seatbelt::profile(&argv(), caps, &hidden);
    let rest = profile
        .strip_prefix(&plain_profile)
        .expect("only added at the end");
    for path in [&file, &gone] {
        let rule = format!("(deny file-read* file-write* (literal \"{path}\"))");
        assert!(rest.contains(&rule), "{rest}");
    }
    let parent = format!("(deny file-write-unlink (literal \"{}\"))", root.display());
    assert!(rest.contains(&parent), "{rest}");

    let _ = std::fs::remove_dir_all(&root);
}

// The plans cover the folder that is set, whether or not it is on the disk when they are made.
#[cfg(unix)]
#[test]
fn a_set_engine_folder_is_covered_without_a_look_at_the_disk() {
    let folder = "/nonexistent/home/.lucid-engine";
    let ctx = SandboxCtx {
        home: "/nonexistent/home".to_owned(),
        engine_files: Some(folder.to_owned()),
        ..ctx()
    };
    let caps = ProfileCaps::TRUSTED_LOCAL;
    let args = bwrap::wrap(BWRAP_BIN, &argv(), caps, &ctx).args;
    assert!(
        at(&args, &["--tmpfs", folder, "--remount-ro", folder]).is_some(),
        "{args:?}"
    );
    let profile = seatbelt::profile(&argv(), caps, &ctx);
    let rule = format!("(deny file* (subpath \"{folder}\"))");
    assert!(profile.contains(&rule), "{profile}");
}

/// The plan of a contained start with `ctx`, or why there is none.
#[cfg(unix)]
fn contained_plan(backend: Backend, ctx: &SandboxCtx) -> Result<SandboxPlan, String> {
    match wrap_for_profile(
        &argv(),
        ProfileCaps::TRUSTED_LOCAL,
        ctx,
        &contained(backend),
    ) {
        SandboxDecision::Spawn { plan, .. } => Ok(plan),
        SandboxDecision::Refuse { reason } => Err(reason),
    }
}

// The folder of the engines' token files is made for a contained start and covered by it, also where the home
// folder is a link and the workspace holds what it leads to. A start that is not contained makes nothing.
#[cfg(unix)]
#[test]
fn a_contained_start_makes_and_covers_the_engine_folder() {
    use std::os::unix::fs::PermissionsExt;
    let root = Folder::new("engine-cover");
    std::fs::create_dir_all(root.path("disk/u")).expect("folder");
    std::os::unix::fs::symlink(root.path("disk/u"), root.path("home")).expect("link");
    let (folder, real) = (
        root.path("home/.lucid-engine"),
        root.path("disk/u/.lucid-engine"),
    );
    let ctx = SandboxCtx {
        home: root.path("home"),
        workspace: root.path("disk"),
        ..ctx()
    };

    wrap_for_profile(&argv(), ProfileCaps::TRUSTED_LOCAL, &ctx, &noop());
    assert!(!std::path::Path::new(&folder).exists(), "made uncontained");

    let args = contained_plan(Backend::Bwrap(BWRAP_BIN.to_owned()), &ctx)
        .expect("starts")
        .args;
    let made = std::fs::metadata(&real).expect("made");
    assert_eq!(made.permissions().mode() & 0o777, 0o700);
    let network = at(&args, &["--unshare-net"]).expect("no network");
    for name in [&real, &folder] {
        let cover = at(&args, &["--tmpfs", name, "--remount-ro", name]).expect("covered");
        assert!(cover > network, "after every mount: {args:?}");
    }
    // The folder on the way to it in the workspace keeps its name.
    let between = root.path("disk/u");
    assert!(
        at(&args, &["--bind", &between, &between]).is_some(),
        "{args:?}"
    );
    // A path among the arguments mounts its folder, here a link to what holds the home folder.
    std::os::unix::fs::symlink(root.path("disk"), root.path("alias")).expect("link");
    let through = [argv()[0].clone(), root.path("alias/note")];
    let covered = SandboxCtx {
        engine_files: Some(folder.clone()),
        ..ctx.clone()
    };
    let args = bwrap::wrap(BWRAP_BIN, &through, ProfileCaps::TRUSTED_LOCAL, &covered).args;
    let shown = root.path("alias/u/.lucid-engine");
    assert!(
        at(&args, &["--tmpfs", &shown, "--remount-ro", &shown]).is_some(),
        "{args:?}"
    );

    let profile = contained_plan(Backend::Seatbelt(SEATBELT_BIN.to_owned()), &ctx)
        .expect("starts")
        .args
        .swap_remove(1);
    let mut rules = vec![
        format!("(deny file* (subpath \"{folder}\"))"),
        format!("(deny file* (subpath \"{real}\"))"),
    ];
    let mut above = Vec::new();
    for path in [&folder, &real] {
        for up in std::path::Path::new(path).ancestors().skip(1) {
            if up.parent().is_some() && !above.contains(&up) {
                above.push(up);
                rules.push(format!(
                    "(deny file-write-unlink (literal \"{}\"))",
                    up.display()
                ));
            }
        }
    }
    let rules = format!("\n{}", rules.join("\n"));
    assert!(profile.ends_with(&rules), "{profile}");

    // No home folder: nothing to cover, and the start goes on.
    let homeless = SandboxCtx {
        home: root.path("nobody"),
        ..ctx
    };
    let args = contained_plan(Backend::Bwrap(BWRAP_BIN.to_owned()), &homeless)
        .expect("starts")
        .args;
    assert!(
        !args.iter().any(|a| a.contains(".lucid-engine")),
        "{args:?}"
    );
}

// A contained start is refused where the folder cannot be covered: a file or a link has its name, or the
// workspace or the start folder is or lies in it, also through a link.
#[cfg(unix)]
#[test]
fn a_start_whose_engine_folder_cannot_be_covered_is_refused() {
    use std::os::unix::fs::symlink;
    let root = Folder::new("engine-refused");
    for dir in ["file", "link", "u/.lucid-engine/key", "elsewhere", "ws"] {
        std::fs::create_dir_all(root.path(dir)).expect("folder");
    }
    std::fs::write(root.path("file/.lucid-engine"), "").expect("file");
    symlink(root.path("elsewhere"), root.path("link/.lucid-engine")).expect("link");
    symlink(root.path("u/.lucid-engine/key"), root.path("ws/key")).expect("link");
    let folder = root.path("u/.lucid-engine");
    let held = |path: &str| {
        format!(
            "{path} lies in LUCID's engine folder ({folder}), which the sandbox is never given; choose another folder"
        )
    };
    let at_home = |home: &str, workspace: String, start: Option<String>| SandboxCtx {
        home: root.path(home),
        workspace,
        start_folder: start,
        ..ctx()
    };
    let cases = ["file", "link"]
        .map(|home| {
            let name = root.path(&format!("{home}/.lucid-engine"));
            let why = format!(
                "{name} is not a folder; remove it; without that folder LUCID's engine files cannot be kept out of the sandbox"
            );
            (at_home(home, root.path("ws"), None), why)
        })
        .into_iter()
        .chain(
            [&folder, &root.path("ws/key"), &root.path("u/.lucid-engine/new")].map(|workspace| {
                (at_home("u", workspace.clone(), None), held(workspace))
            }),
        )
        .chain([(
            at_home("u", root.path("ws"), Some(root.path("ws/key"))),
            held(&root.path("ws/key")),
        )]);
    for (ctx, why) in cases {
        for backend in [
            Backend::Bwrap(BWRAP_BIN.to_owned()),
            Backend::Seatbelt(SEATBELT_BIN.to_owned()),
        ] {
            assert_eq!(contained_plan(backend, &ctx), Err(why.clone()));
        }
    }
}

// A mount for a program's folder shows that folder: only one inside the home folder is added.
#[cfg(unix)]
#[test]
fn a_folder_beside_the_home_folder_whose_name_goes_on_with_a_backslash_gets_no_mount() {
    let omp = strings(&["/home/u\\x/bin/omp", "acp"]);
    assert_eq!(kept_read_only(&omp, &ctx()), Vec::<String>::new());
    let args = bwrap::wrap(BWRAP_BIN, &omp, ProfileCaps::TRUSTED_LOCAL, &ctx()).args;
    let shown = "/home/u\\x/bin";
    assert_eq!(at(&args, &["--ro-bind", shown, shown]), None, "{args:?}");
}

// The folders of the programs the next start trusts stay read-only, though the home folder is writable.
#[test]
fn the_folder_of_a_program_inside_the_home_folder_and_the_callers_folders_are_read_only() {
    let omp = strings(&["/home/u/.bun/bin/omp", "acp"]);
    let args = bwrap::wrap(BWRAP_BIN, &omp, ProfileCaps::TRUSTED_LOCAL, &ctx()).args;
    let home = at(&args, &["--bind-try", "/home/u", "/home/u"]).expect("home");
    let ro = at(
        &args,
        &["--ro-bind", "/home/u/.bun/bin", "/home/u/.bun/bin"],
    )
    .expect("the folder");
    assert!(ro > home, "the later mount wins");
    let profile = seatbelt::profile(&omp, ProfileCaps::TRUSTED_LOCAL, &ctx());
    assert!(
        profile.contains("(deny file-write* (subpath \"/home/u/.bun/bin\"))"),
        "{profile}"
    );

    // Every folder of the caller is denied by a Seatbelt rule. In bubblewrap one the sandbox does not show stays
    // away, and needs no mount.
    let (inside, outside) = (
        "/home/u/.local/share/lucid/runtimes/scanner-venv",
        "/srv/sidecar",
    );
    let more = SandboxCtx {
        read_only: strings(&[inside, outside]),
        ..ctx()
    };
    let args = bwrap::wrap(BWRAP_BIN, &argv(), ProfileCaps::TRUSTED_LOCAL, &more).args;
    assert!(at(&args, &["--ro-bind", inside, inside]).is_some_and(|ro| ro > home));
    assert!(!args.iter().any(|a| a == outside), "{args:?}");
    let profile = seatbelt::profile(&argv(), ProfileCaps::TRUSTED_LOCAL, &more);
    for folder in [inside, outside] {
        assert!(
            profile.contains(&format!("(deny file-write* (subpath \"{folder}\"))")),
            "{folder}"
        );
    }
    // A program directly in the home folder does not make the home folder read-only.
    let in_home = strings(&["/home/u/omp"]);
    let args = bwrap::wrap(BWRAP_BIN, &in_home, ProfileCaps::TRUSTED_LOCAL, &ctx()).args;
    assert_eq!(at(&args, &["--ro-bind", "/home/u", "/home/u"]), None);
    assert_eq!(at(&args, &["--ro-bind", "/home", "/home"]), None);
}

#[test]
fn required_isolation_on_a_host_that_blocks_user_namespaces_refuses_and_says_what_to_do() {
    let reason = resolve("linux", true, &yes, &no).expect_err("a refusal");
    assert!(reason.contains("user namespace"), "{reason}");
    assert!(
        reason.contains("apparmor_restrict_unprivileged_userns"),
        "{reason}"
    );
    assert!(!reason.contains("not installed"), "{reason}");
}

#[test]
fn darwin_resolves_seatbelt_and_discloses_when_it_is_missing_or_cannot_apply_a_profile() {
    let has = |b: &str| b == "sandbox-exec";
    let r = resolve("darwin", false, &has, &yes).expect("a backend");
    assert_eq!(
        (r.backend.name(), r.backend.isolates(), r.disclosed),
        ("seatbelt", true, false)
    );
    let cannot: [(Check<'_>, Check<'_>); 2] = [(&no, &yes), (&has, &no)];
    for (which, probe) in cannot {
        let r = resolve("darwin", false, which, probe).expect("a backend");
        assert_eq!(
            (r.backend.name(), r.backend.isolates(), r.disclosed),
            ("noop", false, true)
        );
    }
}

#[test]
fn windows_takes_no_helper_from_path() {
    let r = resolve("win32", false, &yes, &yes).expect("a backend");
    assert_eq!((r.backend, r.disclosed), (Backend::Noop, true));
}

#[test]
fn required_isolation_with_no_isolating_backend_refuses_on_every_platform() {
    let linux = resolve("linux", true, &no, &no).expect_err("a refusal");
    assert!(linux.contains("bubblewrap"), "{linux}");
    let mac = resolve("darwin", true, &no, &no).expect_err("a refusal");
    assert!(mac.contains("Seatbelt"), "{mac}");
    let win = resolve("win32", true, &no, &no).expect_err("a refusal");
    assert!(win.contains("lucid-appcontainer"), "{win}");
}

#[test]
fn required_isolation_is_satisfied_by_a_working_backend() {
    let has = |b: &str| b == "sandbox-exec";
    let mac = resolve("darwin", true, &has, &yes).expect("a backend");
    assert_eq!(mac.backend.name(), "seatbelt");
    let linux = resolve("linux", true, &yes, &yes).expect("a backend");
    assert_eq!(linux.backend.name(), "bwrap");
}

#[test]
fn required_isolation_on_a_sandboxed_mac_refuses_and_says_what_to_do() {
    let has = |b: &str| b == "sandbox-exec";
    let reason = resolve("darwin", true, &has, &no).expect_err("a refusal");
    assert!(
        reason.contains("nested profiles are not permitted"),
        "{reason}"
    );
    assert!(reason.contains("unsandboxed shell"), "{reason}");
    assert!(!reason.contains("not available"), "{reason}");
}

// -- what a profile becomes --

#[test]
fn bwrap_has_no_network_for_a_profile_without_it_and_without_a_proxy() {
    let off = bwrap::wrap(BWRAP_BIN, &argv(), CONTAINER_LOCAL, &ctx());
    assert_eq!(off.cmd, BWRAP_BIN);
    assert!(off.args.contains(&"--unshare-net".to_owned()));
    let unmediated = bwrap::wrap(BWRAP_BIN, &argv(), ProfileCaps::TRUSTED_LOCAL, &ctx());
    assert!(unmediated.args.contains(&"--unshare-net".to_owned()));
    // A profile without network gets no proxy either.
    let with_proxy = SandboxCtx {
        proxy: Some(proxy(None)),
        ..ctx()
    };
    let off = bwrap::wrap(BWRAP_BIN, &argv(), CONTAINER_LOCAL, &with_proxy);
    assert!(off.args.contains(&"--unshare-net".to_owned()));
    assert_eq!(var(&off, "PI_PROXY"), None);
}

#[test]
fn bwrap_with_a_proxy_is_mediated_and_steers_dns_only_when_the_proxy_holds_port_53() {
    let resolv = "/tmp/lucid-egress-x/resolv.conf";
    let with_dns = SandboxCtx {
        proxy: Some(proxy(Some(resolv))),
        ..ctx()
    };
    let plan = bwrap::wrap(BWRAP_BIN, &argv(), ProfileCaps::TRUSTED_LOCAL, &with_dns);
    assert!(!plan.args.contains(&"--unshare-net".to_owned()));
    assert!(at(&plan.args, &["--ro-bind", resolv, "/etc/resolv.conf"]).is_some());
    assert_eq!(var(&plan, "HTTPS_PROXY"), Some(URL));
    assert_eq!(var(&plan, "HTTP_PROXY"), Some(URL));
    assert_eq!(var(&plan, "PI_PROXY"), Some(URL));
    assert!(var(&plan, "NO_PROXY").is_some_and(|v| v.contains("127.0.0.1")));

    let http_only = SandboxCtx {
        proxy: Some(proxy(None)),
        ..ctx()
    };
    let plan = bwrap::wrap(BWRAP_BIN, &argv(), ProfileCaps::TRUSTED_LOCAL, &http_only);
    assert!(!plan.args.contains(&"--unshare-net".to_owned()));
    assert!(!plan.args.contains(&"/etc/resolv.conf".to_owned()));
    assert_eq!(var(&plan, "HTTPS_PROXY"), Some(URL));
}

#[test]
fn seatbelt_cuts_the_network_and_dns_for_a_profile_without_it_and_without_a_proxy() {
    let plan = seatbelt::wrap(SEATBELT_BIN, &argv(), CONTAINER_LOCAL, &ctx());
    assert_eq!(plan.cmd, SEATBELT_BIN);
    let profile = &plan.args[1];
    assert!(profile.contains("(deny network*)"));
    assert!(profile.contains("mDNSResponder"));
    assert_eq!(var(&plan, "HTTPS_PROXY"), None);

    let unmediated = seatbelt::profile(&argv(), ProfileCaps::TRUSTED_LOCAL, &ctx());
    assert!(unmediated.contains("(deny network*)"));
    assert!(unmediated.contains("mDNSResponder"));
    assert!(!unmediated.contains("localhost:*"));
}

#[test]
fn seatbelt_with_a_proxy_leaves_only_loopback_and_keeps_the_arguments_as_the_tail() {
    let mediated = SandboxCtx {
        proxy: Some(proxy(None)),
        ..ctx()
    };
    let plan = seatbelt::wrap(SEATBELT_BIN, &argv(), ProfileCaps::TRUSTED_LOCAL, &mediated);
    let profile = &plan.args[1];
    assert!(profile.contains("(deny network-outbound)"));
    assert!(profile.contains("(allow network-outbound (remote ip \"localhost:*\"))"));
    assert!(!profile.contains("(deny network*)"));
    assert_eq!(var(&plan, "HTTPS_PROXY"), Some(URL));
    assert_eq!(var(&plan, "PI_PROXY"), Some(URL));
    assert!(var(&plan, "NO_PROXY").is_some_and(|v| v.contains("127.0.0.1")));
    assert_eq!(plan.args[0], "-p");
    assert_eq!(plan.args[2..], argv()[..]);
}

#[test]
fn bwrap_binds_the_workspace_and_home_writable_the_system_read_only_and_keeps_the_arguments() {
    let plan = bwrap::wrap(BWRAP_BIN, &argv(), ProfileCaps::TRUSTED_LOCAL, &ctx());
    assert!(at(&plan.args, &["--bind", "/work/ws", "/work/ws"]).is_some());
    assert!(at(&plan.args, &["--bind-try", "/home/u", "/home/u"]).is_some());
    assert!(at(&plan.args, &["--ro-bind-try", "/usr", "/usr"]).is_some());
    assert_eq!(plan.args[0], "--die-with-parent");
    let sep = at(&plan.args, &["--"]).expect("a separator");
    assert!(sep > 0);
    assert_eq!(plan.args[sep + 1..], argv()[..]);
}

#[test]
fn bwrap_binds_the_packaged_install_root_once_and_before_the_workspace() {
    let omp = "/opt/LucidAgentIDE/resources/repo/node_modules/.bin/omp";
    let gate = "/opt/LucidAgentIDE/resources/repo/harness/omp/security_extension.ts";
    let packaged = strings(&[omp, "acp", "-e", gate]);
    let plan = bwrap::wrap(BWRAP_BIN, &packaged, ProfileCaps::TRUSTED_LOCAL, &ctx());
    let bind = ["--ro-bind-try", "/opt/LucidAgentIDE", "/opt/LucidAgentIDE"];
    let first = at(&plan.args, &bind).expect("the install root");
    assert_eq!(at(&plan.args[first + 1..], &bind), None);
    assert_eq!(at(&plan.args, &["--ro-bind-try", "/opt", "/opt"]), None);
    assert!(first < at(&plan.args, &["--bind", "/work/ws", "/work/ws"]).expect("the workspace"));
    let sep = at(&plan.args, &["--"]).expect("a separator");
    assert_eq!(plan.args[sep + 1..], packaged[..]);
}

// -- LUCID's own folders --

#[test]
fn bwrap_mounts_lucids_folders_read_only_after_the_home_folder_and_before_the_workspace() {
    let own = SandboxCtx {
        install_roots: strings(&["/home/u/lucid"]),
        ..ctx()
    };
    let args = bwrap::wrap(BWRAP_BIN, &argv(), ProfileCaps::TRUSTED_LOCAL, &own).args;
    // Not --ro-bind-try: they must be there.
    let ro = at(&args, &["--ro-bind", "/home/u/lucid", "/home/u/lucid"]).expect("the folder");
    assert!(at(&args, &["--bind-try", "/home/u", "/home/u"]).expect("home") < ro);
    assert!(ro < at(&args, &["--bind", "/work/ws", "/work/ws"]).expect("the workspace"));
}

#[test]
fn seatbelt_denies_writing_lucids_folders_and_a_workspace_inside_one_stays_writable() {
    let own = SandboxCtx {
        install_roots: strings(&["/Users/u/lucid"]),
        ..ctx()
    };
    let p = seatbelt::profile(&argv(), ProfileCaps::TRUSTED_LOCAL, &own);
    let deny = p
        .find("(deny file-write* (subpath \"/Users/u/lucid\"))")
        .expect("the rule");
    let allow = p
        .find("(allow file-write* (subpath \"/work/ws\"))")
        .expect("the rule");
    assert!(allow > deny, "the later rule wins");
    assert!(
        !seatbelt::profile(&argv(), ProfileCaps::TRUSTED_LOCAL, &ctx())
            .contains("(deny file-write* ")
    );
}

// -- the start folder (harness/runs/sandbox_start_folder.test.ts) --

#[test]
fn the_start_folder_is_read_only_after_the_home_and_the_workspace_and_the_program_starts_there() {
    let sf = "/home/u/.config/LucidAgentIDE/omp-start";
    let started = SandboxCtx {
        start_folder: Some(sf.to_owned()),
        ..ctx()
    };
    let args = bwrap::wrap(
        BWRAP_BIN,
        &strings(&["/opt/omp", "acp", "--cwd", "/work/ws"]),
        CONTAINER_LOCAL,
        &started,
    )
    .args;
    let ro = at(&args, &["--ro-bind", sf, sf]).expect("the start folder");
    assert!(ro > at(&args, &["--bind-try", "/home/u", "/home/u"]).expect("home"));
    assert!(ro > at(&args, &["--bind", "/work/ws", "/work/ws"]).expect("the workspace"));
    let chdir = at(&args, &["--chdir", sf]).expect("the start");
    assert!(chdir < at(&args, &["--"]).expect("a separator"));
    let profile = seatbelt::profile(&argv(), CONTAINER_LOCAL, &started);
    assert!(profile.contains(&format!("(deny file-write* (subpath \"{sf}\"))")));
}

// -- omp's daemon folders (harness/runs/sandbox_omp_daemon.test.ts) --

/// The run folders of omp's root `root`.
#[cfg(unix)]
fn run_folders(root: &str) -> Vec<String> {
    ["daemon", "daemons", "collab-hosts"]
        .map(|name| format!("{root}/run/{name}"))
        .to_vec()
}

#[cfg(unix)]
#[test]
fn the_daemon_folders_are_those_below_omps_roots_and_their_profiles_whichever_source_names_one() {
    let root = Folder::new("daemon-roots");
    let (home, state) = (root.path("home"), root.path("state"));
    let omp = format!("{home}/.omp");
    std::fs::create_dir_all(&home).expect("folder");
    std::fs::create_dir_all(&state).expect("folder");
    let of = |vars: &[(&str, &str)]| {
        let env: Env = [("HOME", home.as_str())]
            .iter()
            .chain(vars)
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Daemons::find(&env, &home).covered(Cover::Bwrap)
    };
    let own = run_folders(&omp);
    assert_eq!(of(&[]), own);
    let mut want = own.clone();
    want.extend(run_folders(&format!("{home}/.pi")));
    assert_eq!(
        of(&[
            ("PI_CONFIG_DIR", ".pi"),
            ("XDG_STATE_HOME", &state),
            ("OMP_DAEMON_DIR", "/srv/d"),
        ]),
        want
    );
    // A root outside the home folder, and the home folder itself.
    let want = [
        own.clone(),
        run_folders(&root.path("x")),
        run_folders(&home),
    ]
    .concat();
    let odd = [("PI_CONFIG_DIR", "../x"), ("OMP_CONFIG_DIR", ".")];
    assert_eq!(of(&odd), want);
    for folder in [
        "state/omp",
        "home/.omp/profiles/work/agent",
        "home/.omp/profiles/a",
        "home/.local/state/omp",
    ] {
        std::fs::create_dir_all(root.path(folder)).expect("folder");
    }
    std::fs::write(format!("{omp}/profiles/a-file"), "").expect("write");
    let mut want = own;
    want.extend(["a", "work"].map(|p| format!("{omp}/profiles/{p}/run/daemons")));
    let usual = run_folders(&format!("{home}/.local/state/omp"));
    assert_eq!(of(&[]), [&want[..], &usual[..]].concat());
    std::fs::write(
        format!("{omp}/profiles/work/agent/.env"),
        "OMP_CONFIG_DIR=.other\n",
    )
    .expect("write");
    std::fs::write(format!("{home}/.env"), format!("XDG_STATE_HOME={state}\n")).expect("write");
    want.extend(run_folders(&format!("{home}/.other")));
    want.extend(run_folders(&format!("{state}/omp")));
    want.extend(usual);
    assert_eq!(of(&[]), want);
}

#[cfg(unix)]
#[test]
fn a_daemon_folder_that_is_a_link_to_another_folder_refuses_the_start_a_linked_root_does_not() {
    use std::os::unix::fs::symlink;
    let root = Folder::new("daemon-link");
    let (home, other, gate) = (root.path("home"), root.path("other"), root.path("gate"));
    for dir in [&home, &gate, &format!("{other}/profiles/x/run")] {
        std::fs::create_dir_all(dir).expect("folder");
    }
    symlink(&other, format!("{home}/.omp")).expect("link");
    let start = |backend| {
        let ctx = SandboxCtx {
            daemons: Daemons::find(&Env::new(), &home),
            home: home.clone(),
            ..ctx()
        };
        wrap_for_profile(
            &argv(),
            ProfileCaps::TRUSTED_LOCAL,
            &ctx,
            &contained(backend),
        )
    };
    let backends = || {
        [
            Backend::Bwrap(BWRAP_BIN.to_owned()),
            Backend::Seatbelt(SEATBELT_BIN.to_owned()),
        ]
    };
    for backend in backends() {
        assert!(matches!(start(backend), SandboxDecision::Spawn { .. }));
    }
    // Seatbelt's list has no `run/daemons` folder: a link for one refuses under bubblewrap alone.
    symlink(&gate, format!("{other}/profiles/x/run/daemons")).expect("link");
    let said = format!(
        "omp's daemon folder {home}/.omp/profiles/x/run/daemons is a link to another folder ({}), which cannot be hidden in its place: remove the link to start - refusing to start",
        super::folders::real_place(&gate)
    );
    // Nothing is made through it, nor through a linked folder above.
    std::fs::create_dir_all(format!("{other}/profiles/y")).expect("folder");
    symlink(&gate, format!("{other}/profiles/y/run")).expect("link");
    let _ = Daemons::find(&Env::new(), &home).prepare(Cover::Bwrap);
    assert_eq!(std::fs::read_dir(&gate).expect("folder").count(), 0);
    std::fs::remove_dir_all(format!("{other}/profiles/y")).expect("remove");
    let [bwrap, seatbelt] = backends();
    let refused = SandboxDecision::Refuse { reason: said };
    assert_eq!(start(bwrap), refused);
    assert!(matches!(start(seatbelt), SandboxDecision::Spawn { .. }));
    // A link to nothing counts by the place it names, also through another one.
    let link = format!("{other}/profiles/x/run/daemons");
    let far = root.path("run/daemons");
    std::fs::create_dir_all(root.path("run")).expect("folder");
    symlink("/newroot/etc/x", &far).expect("link");
    // A folder of the same name is another one too, where it is not in a `run` folder.
    let same_name = format!("{gate}/daemons");
    let places = ["/newroot/etc/x", "../../../gate/new", &far, &same_name];
    for to in places {
        std::fs::remove_file(&link).expect("remove");
        symlink(to, &link).expect("link");
        let [bwrap, _] = backends();
        assert!(
            matches!(start(bwrap), SandboxDecision::Refuse { .. }),
            "{to}"
        );
    }
    // A folder on both lists refuses under both.
    std::fs::remove_file(&link).expect("remove");
    let _ = std::fs::remove_dir_all(format!("{other}/run"));
    std::fs::create_dir_all(format!("{other}/run")).expect("folder");
    symlink(&gate, format!("{other}/run/collab-hosts")).expect("link");
    for backend in backends() {
        assert!(matches!(start(backend), SandboxDecision::Refuse { .. }));
    }
}

#[cfg(unix)]
#[test]
fn a_told_daemon_folder_is_judged_as_omp_spells_it_out() {
    let root = Folder::new("daemon-spelled");
    let home = root.path("home");
    let of = |by, value: &str| {
        let env = Env::from([("OMP_DAEMON_DIR".to_owned(), value.to_owned())]);
        Daemons::find(&env, &home).elsewhere(by)
    };
    // A relative value is none, also where it leads to the usual place from here.
    std::fs::create_dir_all(format!("{home}/.omp/run/daemon/sub")).expect("folder");
    let usual = std::fs::canonicalize(format!("{home}/.omp/run/daemon")).expect("folder");
    let relative = format!("{}{}", "../".repeat(64), &usual.to_string_lossy()[1..]);
    assert!(std::path::Path::new(&relative).is_dir(), "{relative}");
    // omp folds `..`, `//` and `.` in the text, and does not ask the disk where a link leads.
    for (link, to) in [("L", "sub"), ("N", "none")] {
        let to = format!("{home}/.omp/run/daemon/{to}");
        std::os::unix::fs::symlink(to, format!("{home}/{link}")).expect("link");
    }
    let spelled = |below: &str| format!("{home}/{below}");
    for by in [Cover::Bwrap, Cover::Seatbelt] {
        assert_eq!(of(by, &relative), Some(relative.clone()));
        for outside in [
            "L/../x",
            "L/../x/",
            "N/../x",
            "L//..//x",
            ".omp/run/daemon/../x",
            ".omp/run/daemon/../../../d/",
        ] {
            let value = spelled(outside);
            assert_eq!(of(by, &value), Some(value), "{by:?}");
        }
        for inside in [
            "L",
            ".omp/run/daemon/",
            ".omp//run/./daemon/x",
            "d/../.omp/run/daemon",
            "L/../.omp/run/daemon/",
        ] {
            let value = spelled(inside);
            assert_eq!(of(by, &value), None, "{value} {by:?}");
        }
    }
}

#[cfg(unix)]
#[test]
fn a_daemon_folder_outside_the_hidden_ones_is_refused_whichever_source_sets_it() {
    let root = Folder::new("daemon-elsewhere");
    let home = root.path("home");
    std::fs::create_dir_all(format!("{home}/.omp/profiles/work")).expect("folder");
    let of = |by, name: &str, value: &str| {
        let env = Env::from([(name.to_owned(), value.to_owned())]);
        Daemons::find(&env, &home).elsewhere(by)
    };
    let both_lists = [Cover::Bwrap, Cover::Seatbelt];
    for name in ["OMP_DAEMON_DIR", "PI_DAEMON_DIR"] {
        for value in [
            format!("{home}/d"),
            home.clone(),
            "/etc/x".to_owned(),
            "relative".to_owned(),
            format!("{home}/.omp/agent"),
        ] {
            for by in both_lists {
                let said = of(by, name, &value);
                assert_eq!(said.as_deref(), Some(value.as_str()), "{name} {by:?}");
            }
        }
        // Its usual place, as a session inside a session has it.
        let usual = format!("{home}/.omp/run/daemon");
        for by in both_lists {
            assert_eq!(of(by, name, &usual), None, "{name} {by:?}");
        }
        // The folder of the sessions' own is on Seatbelt's list, the `run/daemons` ones on bubblewrap's.
        for (on, off, below) in [
            (Cover::Seatbelt, Cover::Bwrap, ".omp/run/contained/1-a"),
            (Cover::Bwrap, Cover::Seatbelt, ".omp/run/daemons/x"),
        ] {
            let value = format!("{home}/{below}");
            assert_eq!(of(on, name, &value), None, "{name} {below}");
            assert_eq!(of(off, name, &value), Some(value.clone()), "{name} {below}");
        }
    }
    let both = Env::from([
        ("PI_DAEMON_DIR".to_owned(), "/srv/pi".to_owned()),
        ("OMP_DAEMON_DIR".to_owned(), "/srv/omp".to_owned()),
    ]);
    let said = Daemons::find(&both, &home).elsewhere(Cover::Bwrap);
    assert_eq!(said.as_deref(), Some("/srv/omp"));
    for file in [".env", ".omp/.env", ".omp/profiles/work/.env"] {
        let path = format!("{home}/{file}");
        std::fs::write(&path, format!("OMP_DAEMON_DIR={path}.d\n")).expect("write");
        assert_eq!(
            Daemons::find(&Env::new(), &home).elsewhere(Cover::Bwrap),
            Some(format!("{path}.d")),
            "{file}"
        );
        std::fs::remove_file(path).expect("remove");
    }
    let env = Env::from([("OMP_DAEMON_DIR".to_owned(), "/srv/d".to_owned())]);
    let ctx = SandboxCtx {
        daemons: Daemons::find(&env, &home),
        ..ctx()
    };
    let caps = ProfileCaps::TRUSTED_LOCAL;
    for resolution in [
        contained(Backend::Bwrap(BWRAP_BIN.to_owned())),
        contained(Backend::Seatbelt(SEATBELT_BIN.to_owned())),
    ] {
        let decision = wrap_for_profile(&argv(), caps, &ctx, &resolution);
        assert!(
            matches!(&decision, SandboxDecision::Refuse { reason } if reason.starts_with("OMP_DAEMON_DIR sets omp's daemon folder to /srv/d,")),
            "{decision:?}"
        );
    }
    let decision = wrap_for_profile(&argv(), caps, &ctx, &noop());
    assert!(
        matches!(decision, SandboxDecision::Spawn { .. }),
        "{decision:?}"
    );
}

/// Whether `plan` keeps `folder` from the child: an empty folder over it or above it, or a deny that no later
/// rule takes back.
#[cfg(unix)]
fn covers(by: Cover, plan: &SandboxPlan, folder: &str) -> bool {
    let holds = |above: &str| std::path::Path::new(folder).starts_with(above);
    match by {
        Cover::Bwrap => {
            let args = &plan.args;
            let end = args.iter().position(|a| a == "--").expect("a program");
            let mut mounts = (0..end).filter_map(|i| match args[i].as_str() {
                "--tmpfs" => Some((true, &args[i + 1])),
                "--bind" | "--bind-try" | "--ro-bind" | "--ro-bind-try" => {
                    Some((false, &args[i + 2]))
                }
                _ => None,
            });
            mounts.rfind(|(_, at)| holds(at)).is_some_and(|m| m.0)
        }
        Cover::Seatbelt => {
            let mut rules = plan.args[1].lines().filter_map(|line| {
                let deny = line.starts_with("(deny file* (subpath ");
                let head = if deny { "deny" } else { "allow" };
                let head = format!("({head} file* (subpath ");
                let quoted = line.strip_prefix(&head)?.strip_suffix("))")?;
                let at: String = serde_json::from_str(quoted).expect("a quoted path");
                holds(&at).then_some(deny)
            });
            rules.next_back() == Some(true)
        }
    }
}

#[cfg(unix)]
#[test]
fn a_folder_a_daemon_is_told_to_use_is_covered_by_the_plan_or_the_start_is_refused() {
    for (by, backend) in [
        (Cover::Bwrap, Backend::Bwrap(BWRAP_BIN.to_owned())),
        (Cover::Seatbelt, Backend::Seatbelt(SEATBELT_BIN.to_owned())),
    ] {
        let root = Folder::new(&format!("one-list-{by:?}"));
        let home = root.path("home");
        let run = format!("{home}/.omp/run");
        for below in [
            "contained/x",
            "daemons/x",
            "session-owners",
            "../profiles/work/run/daemons/x",
        ] {
            std::fs::create_dir_all(format!("{home}/.omp/run/{below}")).expect("folder");
        }
        let names = [
            "daemon",
            "daemon/x",
            "daemons",
            "daemons/x",
            "contained",
            "contained/x",
            "contained/1-b",
            "collab-hosts",
            "session-owners",
            "daemon-contained",
        ];
        let mut told: Vec<String> = names.iter().map(|n| format!("{run}/{n}")).collect();
        told.extend([
            run.clone(),
            format!("{home}/.omp"),
            format!("{home}/.omp/profiles/work/run/daemons/x"),
            format!("{home}/.pi/run/daemon"),
            format!("{home}/d"),
        ]);
        let resolution = contained(backend);
        let mut covered = 0;
        for folder in &told {
            for source in ["environment", ".env", ".omp/.env"] {
                let mut env = Env::new();
                if source == "environment" {
                    env.insert("OMP_DAEMON_DIR".to_owned(), folder.clone());
                } else {
                    let line = format!("OMP_DAEMON_DIR={folder}\n");
                    std::fs::write(format!("{home}/{source}"), line).expect("write");
                }
                let ctx = SandboxCtx {
                    home: home.clone(),
                    daemons: Daemons::find(&env, &home),
                    daemon_dir: Some(format!("{run}/contained/1-a")),
                    windows: super::win_grants::WindowsGrants::default(),
                    proxy: Some(proxy(None)),
                    ..ctx()
                };
                let caps = ProfileCaps::TRUSTED_LOCAL;
                if let SandboxDecision::Spawn { plan, .. } =
                    wrap_for_profile(&argv(), caps, &ctx, &resolution)
                {
                    covered += 1;
                    let said = format!("{by:?}: {folder} ({source}) is accepted and not covered");
                    assert!(covers(by, &plan, folder), "{said}");
                }
                if source != "environment" {
                    std::fs::remove_file(format!("{home}/{source}")).expect("remove");
                }
            }
        }
        assert!(covered >= 6, "{by:?}: {covered}");
    }
}

#[cfg(unix)]
#[test]
fn a_folder_has_a_name_for_each_mount_that_shows_it_or_part_of_it() {
    let root = Folder::new("mount-names");
    let at = |rel: &str| root.path(rel);
    std::fs::create_dir_all(at("home/run/daemon/below")).expect("folder");
    std::fs::create_dir_all(at("apart")).expect("folder");
    std::os::unix::fs::symlink(at("home"), at("link")).expect("link");
    let names = |mounts: &[(&str, &str, &str)]| {
        let args: Vec<String> = mounts
            .iter()
            .flat_map(|(flag, from, to)| [(*flag).to_owned(), at(from), at(to)])
            .collect();
        folders::mount_names(&args, &at("home/run/daemon"))
    };
    // A mount that holds the folder, one of its own, and one through a link, each once.
    assert_eq!(
        names(&[
            ("--bind-try", "home", "home"),
            ("--ro-bind", "home/run/daemon", "home/run/daemon"),
            ("--ro-bind-try", "link", "link"),
        ]),
        [at("home/run/daemon"), at("link/run/daemon")]
    );
    // A mount inside the folder is a name by itself.
    assert_eq!(
        names(&[("--bind", "home/run/daemon/below", "home/run/daemon/below")]),
        [at("home/run/daemon/below")]
    );
    // No mount shows it: one of another folder, one of another path onto a name, and an empty folder.
    assert_eq!(
        names(&[
            ("--bind", "apart", "apart"),
            ("--ro-bind", "apart", "home"),
            ("--tmpfs", "home", "home"),
        ]),
        Vec::<String>::new()
    );
    // A mount that is not on disk yet, below a link, holds what lies in it as one that is.
    let args = ["--bind-try".to_owned(), at("link/new"), at("link/new")];
    let folder = at("link/new/run/daemon");
    assert_eq!(
        folders::mount_names(&args, &folder),
        std::slice::from_ref(&folder)
    );
}

#[cfg(unix)]
#[test]
fn seatbelt_hides_omps_daemon_folders_and_allows_the_sessions_own() {
    let home = "/nonexistent/u";
    let without = SandboxCtx {
        home: home.to_owned(),
        daemons: Daemons::find(&Env::new(), home),
        ..ctx()
    };
    let denied = [
        r#"(deny file* (subpath "/nonexistent/u/.omp/run/daemon"))"#,
        r#"(deny network-outbound (subpath "/nonexistent/u/.omp/run/daemon"))"#,
        r#"(deny file* (subpath "/nonexistent/u/.omp/run/collab-hosts"))"#,
        r#"(deny network-outbound (subpath "/nonexistent/u/.omp/run/collab-hosts"))"#,
        r#"(deny file* (subpath "/nonexistent/u/.omp/run/contained"))"#,
        r#"(deny network-outbound (subpath "/nonexistent/u/.omp/run/contained"))"#,
    ];
    let kept = [
        r#"(deny file-write-unlink (literal "/nonexistent/u/.omp/run"))"#,
        r#"(deny file-write-unlink (literal "/nonexistent/u/.omp"))"#,
        r#"(deny file-write-unlink (literal "/nonexistent/u"))"#,
        r#"(deny file-write-unlink (literal "/nonexistent"))"#,
    ];
    let end = |own: &[&str]| [&denied[..], own, &kept[..]].concat().join("\n");
    let plan = seatbelt::wrap(SEATBELT_BIN, &argv(), ProfileCaps::TRUSTED_LOCAL, &without);
    assert!(plan.args[1].ends_with(&end(&[])), "{}", plan.args[1]);
    // Neither variable is empty: omp would fill it from the user's env files.
    let users = Some("/nonexistent/u/.omp/run/daemon");
    assert_eq!(var(&plan, "OMP_DAEMON_DIR"), users);
    assert_eq!(var(&plan, "OMP_DAEMON_TCP"), Some(" "));
    let bwrap = bwrap::wrap(BWRAP_BIN, &argv(), ProfileCaps::TRUSTED_LOCAL, &without);
    assert_eq!(var(&bwrap, "OMP_DAEMON_DIR"), users);
    assert_eq!(var(&bwrap, "OMP_DAEMON_TCP"), Some(" "));

    let dir = "/nonexistent/u/.omp/run/contained/7-ab";
    let with = SandboxCtx {
        daemon_dir: Some(dir.to_owned()),
        windows: super::win_grants::WindowsGrants::default(),
        ..without
    };
    let own = [
        r#"(allow file-read* (literal "/nonexistent/u/.omp/run/contained"))"#,
        r#"(allow file* (subpath "/nonexistent/u/.omp/run/contained/7-ab"))"#,
    ];
    let plan = seatbelt::wrap(SEATBELT_BIN, &argv(), ProfileCaps::TRUSTED_LOCAL, &with);
    assert!(plan.args[1].ends_with(&end(&own)), "{}", plan.args[1]);
    assert_eq!(var(&plan, "OMP_DAEMON_DIR"), Some(dir));
    // A mediated network: the session may also connect to its own daemon.
    let mediated = SandboxCtx {
        proxy: Some(proxy(None)),
        ..with
    };
    let connect = r#"(allow network-outbound (subpath "/nonexistent/u/.omp/run/contained/7-ab"))"#;
    let plan = seatbelt::wrap(SEATBELT_BIN, &argv(), ProfileCaps::TRUSTED_LOCAL, &mediated);
    assert!(
        plan.args[1].ends_with(&end(&[own[0], own[1], connect])),
        "{}",
        plan.args[1]
    );
    let names: Vec<&str> = plan.env.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(names[..2], ["OMP_DAEMON_DIR", "OMP_DAEMON_TCP"]);
    let off = seatbelt::wrap(SEATBELT_BIN, &argv(), CONTAINER_LOCAL, &mediated);
    assert!(off.args[1].ends_with(&end(&own)), "{}", off.args[1]);
}

#[cfg(unix)]
#[test]
fn prepare_makes_the_folders_a_contained_start_needs_and_sweeps_those_of_ended_sessions() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, SystemTime};
    let root = Folder::new("prepare");
    let mode = |p: &str| std::fs::metadata(p).expect("folder").permissions().mode() & 0o777;
    let home = root.path("home");

    let env = Env::new();
    let prepare = |home: &str, by| Daemons::find(&env, home).prepare(by);
    assert_eq!(prepare(&home, Cover::Bwrap), None);
    for folder in Daemons::find(&env, &home).covered(Cover::Bwrap) {
        assert_eq!(mode(&folder), 0o700, "{folder}");
    }

    // macOS: the folders it denies, and not the `run/daemons` ones.
    let mac = root.path("mac");
    assert!(prepare(&mac, Cover::Seatbelt).is_some());
    for (folder, there) in [("daemon", true), ("collab-hosts", true), ("daemons", false)] {
        let folder = format!("{mac}/.omp/run/{folder}");
        assert_eq!(std::path::Path::new(&folder).is_dir(), there, "{folder}");
    }

    let first = prepare(&home, Cover::Seatbelt).expect("a folder");
    let second = prepare(&home, Cover::Seatbelt).expect("a folder");
    assert_ne!(first, second);
    let all = format!("{home}/.omp/run/contained");
    for own in [&first, &second] {
        assert_eq!(mode(own), 0o700);
        let prefix = format!("{all}/{}-", std::process::id());
        assert!(own.starts_with(&prefix), "{own}");
    }

    let mut ended = std::process::Command::new("true").spawn().expect("true");
    ended.wait().expect("ended");
    let (ended, running) = (ended.id(), std::process::id());
    let week_old = SystemTime::now() - Duration::from_hours(8 * 24);
    let entry = |name: String, age: Option<SystemTime>| {
        let path = format!("{all}/{name}");
        std::fs::create_dir_all(format!("{path}/inside")).expect("folder");
        if let Some(at) = age {
            let folder = std::fs::File::open(&path).expect("open");
            folder.set_modified(at).expect("time");
        }
        std::path::PathBuf::from(path)
    };
    let gone = entry(format!("{ended}-old"), Some(week_old));
    let kept = [
        entry(format!("{ended}-new"), None),
        entry(format!("{running}-old"), Some(week_old)),
        entry("other".to_owned(), Some(week_old)),
    ];
    prepare(&home, Cover::Seatbelt).expect("a folder");
    assert!(!gone.exists(), "{gone:?}");
    for path in kept {
        assert!(path.exists(), "{path:?}");
    }

    // Through a link nothing is made or removed.
    let (linked, there) = (root.path("linked"), root.path("there"));
    let old = format!("{there}/{ended}-old");
    std::fs::create_dir_all(&old).expect("folder");
    let folder = std::fs::File::open(&old).expect("open");
    folder.set_modified(week_old).expect("time");
    std::fs::create_dir_all(format!("{linked}/.omp/run")).expect("folder");
    std::os::unix::fs::symlink(&there, format!("{linked}/.omp/run/contained")).expect("link");
    assert_eq!(prepare(&linked, Cover::Seatbelt), None);
    let left = std::fs::read_dir(&there).expect("folder").flatten();
    let left: Vec<_> = left.map(|e| e.path()).collect();
    assert_eq!(left, [std::path::PathBuf::from(old)]);

    let file = root.program("a-file", 0o600);
    assert_eq!(prepare(&file, Cover::Seatbelt), None);
    // Nothing known: nothing is made.
    assert_eq!(Daemons::default().prepare(Cover::Seatbelt), None);
}

// -- wrap_for_profile: the decision --

#[test]
fn a_failed_resolution_refuses_the_start() {
    let failed: BackendResolution = Err("policy requires isolation".to_owned());
    let d = wrap_for_profile(&argv(), ProfileCaps::TRUSTED_LOCAL, &ctx(), &failed);
    assert_eq!(
        d,
        SandboxDecision::Refuse {
            reason: "policy requires isolation".to_owned()
        }
    );
}

#[test]
fn a_profile_that_may_not_run_programs_is_refused_on_any_backend() {
    for resolution in [bwrap_backend(), noop()] {
        let d = wrap_for_profile(&argv(), READ_ONLY, &ctx(), &resolution);
        let SandboxDecision::Refuse { reason } = d else {
            panic!("started: {d:?}");
        };
        assert!(reason.contains("canExec=false"), "{reason}");
    }
}

#[test]
fn a_profile_without_network_is_refused_on_the_passthrough_and_cut_off_in_a_sandbox() {
    let d = wrap_for_profile(&argv(), CONTAINER_LOCAL, &ctx(), &noop());
    let SandboxDecision::Refuse { reason } = d else {
        panic!("started: {d:?}");
    };
    assert!(reason.contains("canNetwork=false"), "{reason}");

    let d = wrap_for_profile(&argv(), CONTAINER_LOCAL, &ctx(), &bwrap_backend());
    let SandboxDecision::Spawn {
        plan,
        isolated,
        disclosed,
    } = d
    else {
        panic!("refused: {d:?}");
    };
    assert!(isolated && !disclosed);
    assert!(plan.args.contains(&"--unshare-net".to_owned()));

    let seatbelt = Ok(Resolved {
        backend: Backend::Seatbelt(SEATBELT_BIN.to_owned()),
        disclosed: false,
        required: false,
        fallback: Vec::new(),
    });
    let d = wrap_for_profile(&argv(), CONTAINER_LOCAL, &ctx(), &seatbelt);
    let SandboxDecision::Spawn { plan, isolated, .. } = d else {
        panic!("refused: {d:?}");
    };
    assert!(isolated);
    assert!(plan.args[1].contains("(deny network*)"));
}

#[test]
fn the_passthrough_starts_the_same_arguments_and_is_flagged_disclosed() {
    let d = wrap_for_profile(&argv(), ProfileCaps::TRUSTED_LOCAL, &ctx(), &noop());
    let plan = SandboxPlan {
        cmd: "/opt/omp".to_owned(),
        args: argv()[1..].to_vec(),
        env: Vec::new(),
    };
    assert_eq!(
        d,
        SandboxDecision::Spawn {
            plan,
            isolated: false,
            disclosed: true
        }
    );
    // Nothing to start is a refusal, not a start of nothing.
    let d = wrap_for_profile(&[], ProfileCaps::TRUSTED_LOCAL, &ctx(), &noop());
    assert!(matches!(d, SandboxDecision::Refuse { .. }), "{d:?}");
}

#[test]
fn the_disclosure_line_names_the_platform_and_the_state() {
    let line = sandbox_disclosure("darwin");
    assert!(line.contains("darwin"));
    assert!(line.contains("NOT runtime-isolated"));
    assert!(line.contains("ADR-0157"));
}

#[test]
fn the_proxy_variables_steer_omp_too_and_loopback_is_not_proxied() {
    let env = proxy_child_env(URL);
    let get = |name: &str| env.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
    for name in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "http_proxy",
        "https_proxy",
        "PI_PROXY",
        "ALL_PROXY",
        "all_proxy",
    ] {
        assert_eq!(get(name), Some(URL), "{name}");
    }
    assert_eq!(get("NO_PROXY"), Some("localhost,127.0.0.1,::1"));
    assert_eq!(get("no_proxy"), Some("localhost,127.0.0.1,::1"));
}

// -- the plans the TypeScript wrote --

pub(super) fn golden() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/lucid-cli/sandbox.json"
    );
    let text = std::fs::read_to_string(path).expect("sandbox.json");
    serde_json::from_str(&text).expect("JSON")
}

pub(super) fn text(v: &Value) -> String {
    v.as_str().expect("a string").to_owned()
}

/// The variables a case was written with: none when it names none.
pub(super) fn env_of(case: &Value) -> Env {
    case.get("env")
        .map(|env| env.as_object().expect("env"))
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.clone(), text(v)))
        .collect()
}

#[cfg(unix)]
pub(super) fn list(v: &Value) -> Vec<String> {
    v.as_array().expect("a list").iter().map(text).collect()
}

/// A plan as the TypeScript wrote it. The variables keep the order they were set in.
#[cfg(unix)]
pub(super) fn plan_of(v: &Value) -> SandboxPlan {
    let env = v["env"].as_object().expect("env");
    SandboxPlan {
        cmd: text(&v["cmd"]),
        args: list(&v["args"]),
        env: env.iter().map(|(k, v)| (k.clone(), text(v))).collect(),
    }
}

#[cfg(unix)]
#[test]
fn the_bwrap_arguments_and_the_seatbelt_profile_equal_the_typescripts_for_fixed_inputs() {
    let golden = golden();
    let plans = golden["plans"].as_array().expect("plans");
    assert_eq!(plans.len(), 11);
    for case in plans {
        let name = text(&case["name"]);
        let c = &case["ctx"];
        let ctx = SandboxCtx {
            workspace: text(&c["workspace"]),
            start_folder: c.get("startFolder").map(text),
            home: text(&c["home"]),
            proxy: c.get("proxy").map(|p| SandboxProxy {
                http_proxy_url: text(&p["httpProxyUrl"]),
                resolv_conf_path: p.get("resolvConfPath").map(text),
            }),
            install_roots: c.get("installRoots").map(list).unwrap_or_default(),
            read_only: Vec::new(),
            hidden: Vec::new(),
            engine_files: None,
            daemons: Daemons::find(&env_of(case), &text(&c["home"])),
            daemon_dir: c.get("daemonDir").map(text),
            windows: super::win_grants::WindowsGrants::default(),
        };
        let caps = ProfileCaps {
            can_write: case["caps"]["canWrite"] == true,
            can_exec: case["caps"]["canExec"] == true,
            can_network: case["caps"]["canNetwork"] == true,
        };
        let argv = list(&case["argv"]);
        assert_eq!(
            bwrap::wrap(bwrap::PROGRAM, &argv, caps, &ctx),
            plan_of(&case["bwrap"]),
            "bwrap: {name}"
        );
        assert_eq!(
            seatbelt::wrap(seatbelt::PROGRAM, &argv, caps, &ctx),
            plan_of(&case["seatbelt"]),
            "seatbelt: {name}"
        );
    }
}

#[test]
fn every_refusal_disclosure_and_proxy_variable_equals_the_typescripts() {
    let golden = golden();
    for (platform, line) in golden["disclosure"].as_object().expect("disclosure") {
        assert_eq!(sandbox_disclosure(platform), text(line));
    }
    let refused = |caps| match wrap_for_profile(&argv(), caps, &ctx(), &noop()) {
        SandboxDecision::Refuse { reason } => reason,
        SandboxDecision::Spawn { .. } => panic!("started"),
    };
    let refusals = golden["refusals"].as_array().expect("refusals");
    assert_eq!(refusals.len(), 3);
    assert_eq!(
        [refused(READ_ONLY), refused(CONTAINER_LOCAL)],
        [text(&refusals[0]), text(&refusals[1])]
    );
    let elsewhere = &refusals[2];
    let home = text(&elsewhere["ctx"]["home"]);
    let ctx = SandboxCtx {
        daemons: Daemons::find(&env_of(elsewhere), &home),
        home,
        ..ctx()
    };
    let bwrap = contained(Backend::Bwrap(BWRAP_BIN.to_owned()));
    let decision = wrap_for_profile(&argv(), ProfileCaps::TRUSTED_LOCAL, &ctx, &bwrap);
    assert!(
        matches!(&decision, SandboxDecision::Refuse { reason } if *reason == text(&elsewhere["reason"])),
        "{decision:?}"
    );
    let env = golden["proxyEnv"].as_object().expect("proxyEnv");
    let want: Vec<(String, String)> = env.iter().map(|(k, v)| (k.clone(), text(v))).collect();
    assert_eq!(proxy_child_env(URL), want);
}

// The TypeScript leaves an empty path out; so does the Rust.
#[test]
fn an_empty_start_folder_or_resolv_conf_path_is_left_out() {
    let empty = SandboxCtx {
        start_folder: Some(String::new()),
        proxy: Some(proxy(Some(""))),
        ..ctx()
    };
    let none = SandboxCtx {
        proxy: Some(proxy(None)),
        ..ctx()
    };
    let caps = ProfileCaps::TRUSTED_LOCAL;
    assert_eq!(
        bwrap::wrap(BWRAP_BIN, &argv(), caps, &empty),
        bwrap::wrap(BWRAP_BIN, &argv(), caps, &none)
    );
    assert_eq!(
        seatbelt::profile(&argv(), caps, &empty),
        seatbelt::profile(&argv(), caps, &none)
    );
}

#[cfg(windows)]
#[test]
fn an_engines_token_file_does_not_refuse_the_passthrough_start() {
    let ctx = SandboxCtx {
        workspace: "C:\\ws".to_owned(),
        start_folder: None,
        home: "C:\\Users\\u".to_owned(),
        proxy: None,
        install_roots: Vec::new(),
        read_only: Vec::new(),
        hidden: vec!["C:\\Users\\u\\.lucid-engine\\a\\engine-discovery-1.json".to_owned()],
        engine_files: None,
        daemons: Daemons::find(&Env::new(), "C:\\Users\\u"),
        daemon_dir: None,
        windows: super::win_grants::WindowsGrants::default(),
    };
    let noop = Ok(Resolved {
        backend: Backend::Noop,
        disclosed: true,
        required: false,
        fallback: Vec::new(),
    });
    let argv = ["C:\\bun.exe".to_owned()];
    let decided = wrap_for_profile(&argv, ProfileCaps::TRUSTED_LOCAL, &ctx, &noop);
    assert!(
        matches!(
            decided,
            SandboxDecision::Spawn {
                disclosed: true,
                ..
            }
        ),
        "{decided:?}"
    );
}
