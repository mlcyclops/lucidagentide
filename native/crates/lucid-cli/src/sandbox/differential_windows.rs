// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Windows containers for the same inputs through the TypeScript (`windows` of
//! `native/fixtures/lucid-cli/sandbox.json`, written by `sandbox_windows_export.ts`) and through the Rust: equal, but
//! for the differences each test names. Text only, so it runs on every system.

use std::collections::BTreeSet;
use std::io;

use lucid_base::child::Held;
use lucid_policy::managed_config::WhoCanChange;
use serde_json::{Value, json};

use super::daemon::Daemons;
use super::mxc::{self, Mxc, MxcTier};
use super::tests::{env_of, golden, list, plan_of, text};
use super::win_grants::{self, Runtime, WindowsGrants};
use super::windows::{self, Fallback, FallbackKind, Requirement, Runtimes};
use super::{Backend, ProfileCaps, SandboxCtx, SandboxProxy, appcontainer, lookup};
use crate::repo::Env;

const HELPER: &str = r"C:\Lucid\resources\repo\bin\lucid-appcontainer.exe";

fn cases(name: &str) -> Vec<Value> {
    let cases = golden()["windows"][name].as_array().cloned();
    let cases = cases.expect("the cases");
    assert!(!cases.is_empty(), "{name}");
    cases
}

fn some_list(v: &Value) -> Vec<String> {
    if v.is_null() { Vec::new() } else { list(v) }
}

fn some_text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}

fn ctx_of(case: &Value) -> SandboxCtx {
    let ctx = &case["ctx"];
    let env = ctx["env"].as_object().into_iter().flatten();
    SandboxCtx {
        workspace: text(&ctx["workspace"]),
        start_folder: some_text(&ctx["startFolder"]),
        home: r"C:\Users\u".to_owned(),
        proxy: some_text(&case["proxy"]["httpProxyUrl"]).map(|http_proxy_url| SandboxProxy {
            http_proxy_url,
            resolv_conf_path: None,
        }),
        install_roots: Vec::new(),
        read_only: Vec::new(),
        hidden: Vec::new(),
        engine_files: None,
        daemons: Daemons::default(),
        daemon_dir: None,
        windows: WindowsGrants {
            rx: some_list(&ctx["grantRx"]),
            rw: some_list(&ctx["grantRw"]),
            tmp_dir: some_text(&ctx["tmpDir"]),
            env: env.map(|(k, v)| (k.clone(), text(v))).collect(),
        },
    }
}

#[test]
fn both_containers_are_started_with_the_typescripts_arguments_folders_and_network() {
    for case in cases("plans") {
        let caps = ProfileCaps {
            can_write: case["caps"]["canWrite"] == true,
            can_exec: case["caps"]["canExec"] == true,
            can_network: case["caps"]["canNetwork"] == true,
        };
        let ctx = ctx_of(&case);
        let mut ours = appcontainer::wrap(HELPER, &list(&case["argv"]), caps, &ctx);
        let mut theirs = plan_of(&case["helper"]);
        // One value for each name is what a start gets; the order says nothing.
        ours.env.sort();
        ours.env.dedup_by(|later, kept| {
            let same = later.0 == kept.0;
            if same {
                assert_eq!(kept.0, "PI_PROXY", "{case}");
                kept.1.clone_from(&"http://user".to_owned());
            }
            same
        });
        theirs.env.sort();
        assert_eq!(ours, theirs, "{case}");
        let requests = case["requests"].as_array().expect("requests");
        assert_eq!(requests.len(), 3);
        for r in requests {
            let tier = MxcTier::named(r["tier"].as_str().expect("tier")).expect("known");
            let sorted = |mut request: Value| {
                let env = request["process"]["env"].as_array_mut().expect("env");
                env.sort_by_key(ToString::to_string);
                request
            };
            assert_eq!(
                sorted(mxc::request(caps, &ctx, tier)),
                sorted(r["request"].clone()),
                "{case}"
            );
        }
    }
    let probe = mxc::probe_request(r"C:\Temp\lucid-mxc-probe");
    assert_eq!(probe, golden()["windows"]["probeRequest"]);
}

#[test]
fn a_session_is_given_the_folders_and_variables_the_typescript_gives_it() {
    for case in cases("grants") {
        let i = &case["input"];
        let ours = win_grants::runtime_grants(&Runtime {
            repo: i["repoRoot"].as_str().expect("repo"),
            home: i["home"].as_str().expect("home"),
            bun: i["bunBin"].as_str(),
            omp: i["ompBin"].as_str(),
            shell: i["shellPath"].as_str(),
            git: i["gitRoot"].as_str(),
        });
        let ours = json!({ "grantRx": ours.rx, "grantRw": ours.rw, "tmpDir": ours.tmp_dir });
        assert_eq!(ours, case["out"], "{case}");
    }
    for case in cases("shellPaths") {
        let yml = text(&case["yml"]);
        assert_eq!(
            win_grants::omp_shell_path(&yml),
            some_text(&case["out"]),
            "{yml:?}"
        );
    }
    for case in cases("gits") {
        let env: Env = env_of(&case)
            .into_iter()
            // As this program holds its environment on Windows.
            .map(|(k, v)| (k.to_uppercase(), v))
            .collect();
        assert_eq!(
            win_grants::git_candidates(&env),
            list(&case["candidates"]),
            "{case}"
        );
        let there = list(&case["there"]);
        let exists = |p: &str| there.iter().any(|t| p == format!(r"{t}\cmd\git.exe"));
        let names = |folder: &str| some_list(&case["names"][folder]);
        let root = win_grants::git_root(&env, &exists, &names);
        assert_eq!(
            root,
            some_text(&case["out"]).or_else(|| some_text(&case["root"])),
            "{case}"
        );
    }
    for case in cases("paths") {
        let first = r"C:\Lucid\resources\repo\tools\git-broker";
        assert_eq!(
            win_grants::path_with(case["path"].as_str().expect("path"), first),
            text(&case["out"])
        );
    }
    let carried = &golden()["windows"]["carried"];
    let mut env = env_of(carried);
    // The one difference: what a terminal needs, which the engine's agent has no use for.
    env.insert("TERM".to_owned(), "xterm".to_owned());
    let mut ours = win_grants::carried_env(&env);
    ours.retain(|(name, _)| name != "TERM");
    let theirs: BTreeSet<(String, String)> = carried["out"]
        .as_object()
        .expect("variables")
        .iter()
        .map(|(k, v)| (k.clone(), text(v)))
        .collect();
    assert_eq!(BTreeSet::from_iter(ours), theirs);
}

fn kind_of(name: &str) -> FallbackKind {
    use FallbackKind as K;
    let all = [
        K::UserOff,
        K::MxcPrepPending,
        K::MxcLoopback,
        K::MxcRoundTrip,
        K::MxcRefused,
        K::MxcNoProbe,
        K::HelperLoopback,
        K::HelperProbe,
        K::MxcNotStaged,
        K::HelperMissing,
    ];
    let found = all.into_iter().find(|k| k.name() == name);
    found.unwrap_or_else(|| panic!("a kind this program does not know: {name}"))
}

fn fallback_of(v: &Value) -> Option<Fallback> {
    Some(Fallback::new(
        kind_of(v["kind"].as_str()?),
        text(&v["detail"]),
    ))
}

fn executor() -> Mxc {
    Mxc {
        exe: r"C:\Lucid\resources\mxc\win32-x64\wxc-exec.exe".to_owned(),
        tier: MxcTier::AppContainerDacl,
        requests: r"C:\Lucid\mxc-requests".to_owned(),
    }
}

#[test]
fn the_container_or_the_reason_for_none_is_the_typescripts() {
    let seen = text(&golden()["windows"]["roundTrip"]);
    let mut other = 0;
    for case in cases("resolutions") {
        let state = |name: &str| case["mxc"] == name;
        let found = Runtimes {
            mxc: if state("works") || state("broken") {
                Ok(executor())
            } else {
                Err(fallback_of(&case["given"]))
            },
            helper: if case["helper"] == "works" || case["helper"] == "broken" {
                Ok(HELPER.to_owned())
            } else {
                Err(fallback_of(&case["helperGiven"]))
            },
            untrusted: None,
        };
        let required = if case["requireIsolation"] == true {
            Requirement::Isolation
        } else {
            Requirement::None
        };
        let mxc_works = |_: &Mxc| {
            if state("works") {
                Ok(())
            } else {
                Err(seen.clone())
            }
        };
        let ours = windows::resolve(&found, &mxc_works, &|_| case["helper"] == "works", required);
        let out = &case["out"];
        match ours {
            Ok(r) => {
                assert_eq!(r.backend.name(), text(&out["backend"]), "{case}");
                assert_eq!(r.disclosed, out["disclosed"] == true, "{case}");
                let theirs: Vec<Fallback> = out["fallback"]
                    .as_array()
                    .expect("fallback")
                    .iter()
                    .filter_map(fallback_of)
                    .collect();
                assert_eq!(r.fallback, theirs, "{case}");
            }
            Err(reason) if reason == some_text(&out["reason"]).unwrap_or_default() => {}
            // The TypeScript says of a helper without its exemption that it is not installed.
            Err(reason) => {
                assert!(out["reason"].is_string(), "{case}");
                assert!(reason.ends_with("why helper-loopback"), "{reason}: {case}");
                other += 1;
            }
        }
    }
    assert!(other > 0);
}

#[test]
fn what_the_executor_and_the_agent_answer_is_read_as_the_typescript_reads_it() {
    for case in cases("probes") {
        let ours = mxc::parse_probe(case["stdout"].as_str().expect("stdout"))
            .map(|p| json!({ "tier": p.tier.name(), "prepNeeded": p.prep_needed }));
        assert_eq!(ours.unwrap_or(Value::Null), case["out"], "{case}");
    }
    for case in cases("verdicts") {
        // The code of a crash is a negative number here, and the same 32 bits.
        let code = case["exitCode"]
            .as_u64()
            .and_then(|c| u32::try_from(c).ok());
        let ours = windows::runtime_verdict(Ok(Held {
            code: code.map(u32::cast_signed),
            stdout: text(&case["stdout"]).into_bytes(),
            stderr: text(&case["stderr"]).into_bytes(),
        }));
        assert_eq!(ours.err(), some_text(&case["out"]["reason"]), "{case}");
    }
    let late = windows::runtime_verdict(Err(io::ErrorKind::TimedOut.into()));
    assert_eq!(
        late.unwrap_err(),
        "the contained agent runtime did not answer --version in time"
    );
    for case in cases("commandLines") {
        let argv = list(&case["argv"]);
        let ours = windows::too_long(&argv[0], &argv[1..]);
        assert_eq!(ours, some_text(&case["out"]));
    }
}

#[test]
fn a_program_that_is_there_and_not_trusted_starts_nothing_unless_the_sandbox_is_off_or_another_contains()
 {
    let why = "S-1-1-0 can change it";
    let at = |mxc: Result<Mxc, Option<Fallback>>| {
        let found = Runtimes {
            mxc,
            helper: Err(None),
            untrusted: Some(why.to_owned()),
        };
        windows::resolve(&found, &|_| Ok(()), &|_| true, Requirement::None)
    };
    let refused = at(Err(None)).expect_err("a refusal");
    assert!(refused.starts_with(why), "{refused}");
    let off =
        at(Err(Some(Fallback::new(FallbackKind::UserOff, "off")))).expect("the user's own choice");
    assert_eq!((off.backend, off.disclosed), (Backend::Noop, true));
    let other = at(Ok(executor())).expect("the other one");
    assert!(other.backend.isolates());
}

#[test]
fn a_helper_is_trusted_only_where_no_session_can_have_changed_it() {
    const USER: &str = "S-1-5-21-1-2-3-1001";
    let path = r"C:\Lucid\repo\bin\lucid-appcontainer.exe";
    let who = |owner: &str, others: Option<&[&str]>| {
        Ok(WhoCanChange {
            owner: owner.to_owned(),
            owner_is_system: owner == "S-1-5-18",
            others: others.map(|o| o.iter().map(|s| (*s).to_owned()).collect()),
        })
    };
    let judge = |facts, writable: &str| {
        lookup::distrust(path, facts, USER, &[writable.to_owned()]).is_none()
    };
    let far = r"D:\work";
    // An installation for all users, one for this user, and a checkout on a second drive.
    for (owner, others) in [
        ("S-1-5-18", &[][..]),
        (USER, &[USER][..]),
        (USER, &["S-1-5-11"][..]),
    ] {
        assert!(judge(who(owner, Some(others)), far), "{owner} {others:?}");
    }
    let bad = [
        who("S-1-5-21-1-2-3-1002", Some(&[])),
        who(USER, None),
        who(USER, Some(&["S-1-1-0"])),
        who(USER, Some(&["S-1-5-32-545"])),
        who(USER, Some(&["S-1-15-2-1"])),
        who(USER, Some(&["S-1-15-3-4096"])),
        who(USER, Some(&[USER, ""])),
        Err("denied".to_owned()),
    ];
    for facts in bad {
        assert!(!judge(facts.clone(), far), "{facts:?}");
    }
    // The workspace is the checkout, or the folder above it, in other capitals.
    for folder in [r"C:\lucid\REPO", r"C:\Lucid\", path] {
        assert!(!judge(who("S-1-5-18", Some(&[])), folder), "{folder}");
    }
    // A neighbour whose name goes on is another folder.
    assert!(judge(who(USER, Some(&[])), r"C:\Lucid\rep"));
    // Without an owner of its own to compare with, only the system's is trusted.
    let unknown = lookup::distrust(path, who("", Some(&[])), "", &[]);
    assert!(unknown.is_some());
}

#[test]
fn a_token_file_in_a_folder_a_container_is_given_starts_nothing() {
    let case = json!({ "ctx": { "workspace": r"D:\ws", "grantRw": [r"C:\Users\u\.omp"] } });
    let mut ctx = ctx_of(&case);
    let program = r"C:\Lucid\bun.exe";
    assert_eq!(windows::folder_refusal(&ctx, program), None);
    ctx.hidden = vec![r"C:\Users\u\AppData\engine-discovery-1.json".to_owned()];
    assert_eq!(windows::folder_refusal(&ctx, program), None);
    ctx.hidden = vec![r"C:\Users\U\.omp\engine-discovery-1.json".to_owned()];
    let why = windows::folder_refusal(&ctx, program).expect("a refusal");
    assert!(why.contains("engine-discovery-1.json"), "{why}");
}

#[test]
fn what_an_mxc_session_is_started_with_is_out_of_its_reach_and_does_not_stay() {
    let (home, local) = (r"C:\Users\u", r"C:\Users\u\AppData\Local");
    let fallback = mxc::request_dir(None, local, home);
    assert_eq!(fallback, format!(r"{local}\LucidAgentIDE\mxc-requests"));
    // A session may write everything in ~/.omp.
    let in_omp = mxc::request_dir(Some(r"C:\Users\U\.omp\data"), local, home);
    assert_eq!(in_omp, fallback);
    assert_eq!(
        mxc::request_dir(Some(r"D:\data"), local, home),
        r"D:\data\mxc-requests"
    );

    let name = format!("lucid-mxc-{}", std::process::id());
    let dir = std::env::temp_dir().join(name).join("mxc-requests");
    let requests = dir.to_string_lossy().into_owned();
    let mxc = Mxc {
        requests: requests.clone(),
        ..executor()
    };
    let argv = [r"C:\bun.exe".to_owned()];
    let caps = ProfileCaps::TRUSTED_LOCAL;
    let ctx = ctx_of(&json!({ "ctx": { "workspace": requests } }));
    let why = mxc::wrap(&mxc, &argv, caps, &ctx).expect_err("its own folder");
    assert!(why.contains(&requests) && !dir.exists(), "{why}");

    let ctx = ctx_of(&json!({ "ctx": { "workspace": r"D:\ws" } }));
    std::fs::create_dir_all(&dir).expect("folder");
    let hour = std::time::Duration::from_hours(1);
    let old = std::time::SystemTime::now() - hour;
    let (stale, other) = (dir.join(format!("{:032x}.json", 7)), dir.join("notes.json"));
    for path in [&stale, &other] {
        let file = std::fs::File::create(path).expect("file");
        file.set_modified(old).expect("its time");
    }
    let first = mxc::wrap(&mxc, &argv, caps, &ctx).expect("a plan");
    let second = mxc::wrap(&mxc, &argv, caps, &ctx).expect("a plan");
    assert!(!stale.exists() && other.exists());
    // The first start's file is of now, so the second leaves it to its executor.
    let there = |plan: &super::SandboxPlan| std::path::Path::new(&plan.args[1]).exists();
    assert!(there(&first) && there(&second));
    mxc::release(&first.args);
    assert!(!there(&first) && there(&second));
    // The arguments of no plan of this module name a file to delete.
    let foreign = ["--config", &other.to_string_lossy(), "--"].map(str::to_owned);
    mxc::release(&foreign);
    assert!(other.exists());
    std::fs::remove_dir_all(dir.parent().expect("parent")).expect("removed");
}

/// An empty folder of this test, by its real path.
#[cfg(unix)]
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("lucid-win-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("folder");
    dir.canonicalize().expect("its real path")
}

#[cfg(unix)]
#[test]
fn the_shell_of_the_settings_counts_where_its_file_is_and_by_its_real_place() {
    use std::os::unix::fs::symlink;
    let root = scratch("shell");
    let at = |rest: &str| root.join(rest).to_string_lossy().into_owned();
    for folder in ["protected", "git/bin", "ws/bin", "links"] {
        std::fs::create_dir_all(root.join(folder)).expect("folder");
    }
    std::fs::write(at("protected/id"), "").expect("file");
    for shell in ["git/bin/bash.exe", "ws/bin/bash.exe"] {
        std::fs::write(at(shell), "").expect("file");
    }
    symlink(at("git/bin/bash.exe"), at("links/bash.exe")).expect("link");
    symlink(at("protected/id"), at("links/sh.exe")).expect("link");
    let ws = at("ws/bin");
    let judge = |shell: &str| {
        let shell = at(shell);
        super::windows_host::pinned_shell(&format!("shellPath: {shell}\n"), &[&ws])
    };
    let git = Some(at("git/bin/bash.exe"));
    assert_eq!(judge("git/bin/bash.exe"), git);
    assert_eq!(judge("links/bash.exe"), git);
    assert_eq!(judge("protected/bash.exe"), None);
    assert_eq!(judge("missing/bash.exe"), None);
    assert_eq!(judge("ws/bin/bash.exe"), None);
    // The real name decides whether it is a shell.
    let odd = judge("links/sh.exe").expect("the file it leads to");
    assert_eq!(win_grants::shell_root(&odd, r"C:\Users\u"), None);
    assert_eq!(
        super::windows_host::pinned_shell("shellPath: bash.exe", &[]),
        None
    );
    std::fs::remove_dir_all(root).expect("removed");
}

#[cfg(unix)]
#[test]
fn a_folder_is_judged_by_its_name_and_by_its_real_place() {
    use std::os::unix::fs::symlink;
    let root = scratch("places");
    let at = |rest: &str| root.join(rest).to_string_lossy().into_owned();
    for folder in ["data/mxc-requests", "omp/run", "ws", "other"] {
        std::fs::create_dir_all(root.join(folder)).expect("folder");
    }
    symlink(at("data"), at("to-data")).expect("link");
    let refusal = |ws: &str, rw: &str| {
        let grants = win_grants::WindowsGrants {
            rw: vec![at(rw)],
            ..Default::default()
        };
        super::windows_host::data_refusal(&at(ws), &grants, Some(&at("data")))
    };
    assert_eq!(refusal("ws", "omp"), None);
    assert!(refusal("to-data", "omp").is_some());
    assert!(refusal("ws", "to-data").is_some());

    let mxc = Mxc {
        requests: at("data/mxc-requests"),
        ..executor()
    };
    let ctx = ctx_of(&json!({ "ctx": { "workspace": at("to-data") } }));
    let argv = [r"C:\bun.exe".to_owned()];
    let plan = mxc::wrap(&mxc, &argv, ProfileCaps::TRUSTED_LOCAL, &ctx);
    assert!(plan.is_err(), "{plan:?}");

    let tmp = |name: &str| super::windows_host::tmp_refusal(&at(name), &at("omp"));
    std::fs::create_dir(at("omp/tmp")).expect("folder");
    symlink(at("other"), at("omp/away")).expect("link");
    symlink(at("omp/run"), at("omp/within")).expect("link");
    assert_eq!(tmp("omp/tmp"), None);
    assert_eq!(tmp("omp/within"), None);
    assert!(tmp("omp/away").is_some_and(|why| why.contains(&at("other"))));
    std::fs::remove_dir_all(root).expect("removed");
}

#[cfg(unix)]
#[test]
fn a_check_of_a_container_runs_in_the_folder_of_its_program() {
    use std::os::unix::fs::PermissionsExt as _;
    let root = scratch("checks");
    let program = root.join("program");
    let script = "#!/bin/sh\npwd -P >> seen\n[ \"$1\" = --probe ] && echo '{\"tier\":\"base-container\"}' && exit\necho lucid-appcontainer-stdio-ok lucid-mxc-stdio-ok\n";
    std::fs::write(&program, script).expect("script");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let program = program.to_string_lossy().into_owned();
    assert!(appcontainer::probe(&program, "cmd"));
    assert!(mxc::read_probe(&program).is_some());
    let mxc = Mxc {
        exe: program,
        requests: root.join("mxc-requests").to_string_lossy().into_owned(),
        ..executor()
    };
    assert_eq!(mxc::round_trip(&mxc, "cmd"), Ok(()));
    let seen = std::fs::read_to_string(root.join("seen")).expect("where they ran");
    let here = root.to_string_lossy().into_owned();
    assert_eq!(seen.lines().collect::<Vec<_>>(), [here.as_str(); 3]);
    std::fs::remove_dir_all(root).expect("removed");
}

#[test]
fn a_session_without_a_container_is_never_said_to_have_failed_a_check_it_did_not_take() {
    for case in cases("resolutions") {
        let Some(why) = fallback_of(&case["out"]["fallback"][0]) else {
            continue;
        };
        let lines = windows::passthrough_lines(&why);
        assert!(lines[0].contains(why.kind.name()) && lines[0].contains(&why.detail));
        let failed = !matches!(
            why.kind,
            FallbackKind::UserOff
                | FallbackKind::MxcPrepPending
                | FallbackKind::MxcLoopback
                | FallbackKind::HelperLoopback
        );
        assert_eq!(
            lines[1].contains("failed their containment probe"),
            failed,
            "{lines:?}"
        );
    }
}
