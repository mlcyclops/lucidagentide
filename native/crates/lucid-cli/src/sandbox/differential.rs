// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The differential test of the sandbox: the same cases through the TypeScript (the `decisions` of
//! `native/fixtures/lucid-cli/sandbox.json`, written by `export.ts`) and through the Rust.
//!
//! A case is looser when the Rust lets through what the TypeScript does not: a start where the TypeScript
//! refuses, a start that is not contained where the TypeScript contains it, or a plan with a network, a visible
//! path, a writable path or a missing rule the TypeScript's plan does not have. There must be none. A case is
//! stricter when the Rust lets less through, and its kind must be one of the listed ones.

use std::collections::BTreeSet;

use serde_json::Value;

use super::folders::path_covered;
use super::tests::{golden, list, plan_of, resolve, text};
use super::{
    ProfileCaps, SandboxCtx, SandboxDecision, SandboxPlan, SandboxProxy, wrap_for_profile,
};

const EMPTY: &str = "an empty argument list is refused";
const HELPER: &str = "Windows with a lucid-appcontainer helper installed is refused";
const PROGRAM_FOLDER: &str = "the folder of a program inside the home folder is read-only";

/// What a contained program may do with a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Access {
    Absent,
    ReadOnly,
    Writable,
}

/// What a bwrap argument list means.
#[derive(Debug, Default, PartialEq, Eq)]
struct Bwrap {
    /// The mounts in order: the later one wins.
    mounts: Vec<(String, Access)>,
    /// The mounts without `-try`: the start fails when the path is missing, where a `-try` mount is skipped and
    /// leaves the path as the mount below it has it.
    required: Vec<(String, Access)>,
    network_off: bool,
    /// Everything else, which must be the same on both sides: the other options, the working folder, the
    /// `resolv.conf`, a mount of one path at another, and the program with its arguments.
    rest: Vec<String>,
}

fn bwrap_of(args: &[String]) -> Bwrap {
    let mut out = Bwrap::default();
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let mut value = || it.next().expect("an option value").clone();
        match flag.as_str() {
            "--unshare-net" => out.network_off = true,
            "--tmpfs" => out.mounts.push((value(), Access::Writable)),
            "--bind" | "--bind-try" | "--ro-bind" | "--ro-bind-try" => {
                let (from, to) = (value(), value());
                let access = if flag.starts_with("--ro") {
                    Access::ReadOnly
                } else {
                    Access::Writable
                };
                if from != to {
                    out.rest.extend([flag.clone(), from, to.clone()]);
                }
                if !flag.ends_with("-try") {
                    out.required.push((to.clone(), access));
                }
                out.mounts.push((to, access));
            }
            "--die-with-parent" => out.rest.push(flag.clone()),
            "--proc" | "--dev" | "--chdir" | "--remount-ro" => {
                out.rest.extend([flag.clone(), value()]);
            }
            "--" => {
                out.rest.push(flag.clone());
                out.rest.extend(it.by_ref().cloned());
            }
            other => panic!("an option this test does not know: {other}"),
        }
    }
    out
}

impl Bwrap {
    fn access(&self, path: &str) -> Access {
        let covering = self
            .mounts
            .iter()
            .rev()
            .find(|(m, _)| path_covered(path, &[m]));
        covering.map_or(Access::Absent, |(_, access)| *access)
    }
}

/// What a Seatbelt profile means for writing.
#[derive(Debug, Default, PartialEq, Eq)]
struct Seatbelt {
    /// The write rules in order, `true` for allow: the later one wins, and without one writing is allowed.
    write: Vec<(String, bool)>,
    /// The folders that may not be removed or renamed.
    kept: BTreeSet<String>,
    /// Every other line, which must be the same on both sides: the network rules.
    rest: Vec<String>,
}

fn seatbelt_of(profile: &str) -> Seatbelt {
    let mut out = Seatbelt::default();
    let path = |line: &str, head: &str| -> Option<String> {
        let quoted = line.strip_prefix(head)?.strip_suffix("))")?;
        Some(serde_json::from_str(quoted).expect("a quoted path"))
    };
    for line in profile.split('\n') {
        if let Some(p) = path(line, "(deny file-write* (subpath ") {
            out.write.push((p, false));
        } else if let Some(p) = path(line, "(allow file-write* (subpath ") {
            out.write.push((p, true));
        } else if let Some(p) = path(line, "(deny file-write-unlink (literal ") {
            out.kept.insert(p);
        } else {
            assert!(
                !line.contains("file-"),
                "a file rule this test does not know: {line}"
            );
            out.rest.push(line.to_owned());
        }
    }
    out
}

impl Seatbelt {
    fn access(&self, path: &str) -> Access {
        let rule = self
            .write
            .iter()
            .rev()
            .find(|(p, _)| path_covered(path, &[p]));
        if rule.is_none_or(|(_, allow)| *allow) {
            Access::Writable
        } else {
            Access::ReadOnly
        }
    }
}

/// Every path a rule names, and one inside each: between them, what a plan allows cannot change.
fn probes<'a>(paths: impl Iterator<Item = &'a String>) -> Vec<String> {
    paths
        .flat_map(|p| [p.clone(), format!("{p}/.differential-probe")])
        .collect()
}

/// How the Rust plan compares with the TypeScript's: `Err` with the reason when it is looser, else whether it is
/// stricter.
fn compare(ts: &SandboxPlan, rust: &SandboxPlan) -> Result<bool, String> {
    let name = ts.cmd.as_str();
    if !matches!(name, "bwrap" | "sandbox-exec") {
        // Not contained: the same start, or it is looser.
        return if rust == ts {
            Ok(false)
        } else {
            Err(format!("the start is {rust:?}"))
        };
    }
    // The sandbox program: the same one, by an absolute path.
    if rust
        .cmd
        .strip_suffix(name)
        .is_none_or(|folder| !folder.starts_with('/') || !folder.ends_with('/'))
    {
        return Err(format!("the program is {} for {name}", rust.cmd));
    }
    if rust.env != ts.env {
        return Err(format!("the variables are {:?} for {:?}", rust.env, ts.env));
    }
    let stricter = std::cell::Cell::new(false);
    let weigh = |what: &str, rust: Access, ts: Access| match rust.cmp(&ts) {
        std::cmp::Ordering::Greater => Err(format!("{what} is {rust:?} for {ts:?}")),
        std::cmp::Ordering::Less => {
            stricter.set(true);
            Ok(())
        }
        std::cmp::Ordering::Equal => Ok(()),
    };
    match name {
        "bwrap" => {
            let (t, r) = (bwrap_of(&ts.args), bwrap_of(&rust.args));
            if r.rest != t.rest {
                return Err(format!("the options are {:?} for {:?}", r.rest, t.rest));
            }
            let net = |off| {
                if off {
                    Access::Absent
                } else {
                    Access::Writable
                }
            };
            weigh("the network", net(r.network_off), net(t.network_off))?;
            if let Some((path, _)) = t.required.iter().find(|m| !r.required.contains(m)) {
                return Err(format!("the mount of {path} may be skipped"));
            }
            for q in probes(t.mounts.iter().chain(&r.mounts).map(|(p, _)| p)) {
                weigh(&q, r.access(&q), t.access(&q))?;
            }
        }
        "sandbox-exec" => {
            let (t, r) = (seatbelt_of(&ts.args[1]), seatbelt_of(&rust.args[1]));
            if r.rest != t.rest || rust.args[0] != ts.args[0] || rust.args[2..] != ts.args[2..] {
                return Err(format!(
                    "the profile or the arguments differ: {:?} for {:?}",
                    rust.args, ts.args
                ));
            }
            if let Some(gone) = t.kept.difference(&r.kept).next() {
                return Err(format!("{gone} may be removed"));
            }
            stricter.set(r.kept.len() > t.kept.len());
            for q in probes(t.write.iter().chain(&r.write).map(|(p, _)| p)) {
                weigh(&q, r.access(&q), t.access(&q))?;
            }
        }
        _ => unreachable!("one of the two names"),
    }
    Ok(stricter.get())
}

/// How much a decision lets through: a refusal least, a contained start more, a start that is not contained most.
fn rank(d: &SandboxDecision) -> u8 {
    match d {
        SandboxDecision::Refuse { .. } => 0,
        SandboxDecision::Spawn { isolated: true, .. } => 1,
        SandboxDecision::Spawn { .. } => 2,
    }
}

/// The TypeScript's decision of one case.
fn decision_of(v: &Value) -> SandboxDecision {
    if v["action"] == "refuse" {
        return SandboxDecision::Refuse {
            reason: text(&v["reason"]),
        };
    }
    // An empty argument list leaves the TypeScript passthrough without a program.
    let cmd = v["plan"]["cmd"].as_str().unwrap_or_default();
    let plan =
        serde_json::json!({ "cmd": cmd, "args": v["plan"]["args"], "env": v["plan"]["env"] });
    SandboxDecision::Spawn {
        plan: plan_of(&plan),
        isolated: v["isolated"] == true,
        disclosed: v["disclosed"] == true,
    }
}

/// The Rust's decision of one case.
fn rust_decision(case: &Value) -> SandboxDecision {
    let (on_path, works) = (case["onPath"] == true, case["works"] == true);
    let resolution = resolve(
        &text(&case["platform"]),
        case["requireIsolation"] == true,
        &|_| on_path,
        &|_| works,
    );
    let caps = ProfileCaps {
        can_write: case["caps"]["canWrite"] == true,
        can_exec: case["caps"]["canExec"] == true,
        can_network: case["caps"]["canNetwork"] == true,
    };
    let ctx = SandboxCtx {
        workspace: text(&case["ctx"]["workspace"]),
        start_folder: Some(text(&case["ctx"]["startFolder"])),
        home: text(&case["ctx"]["home"]),
        proxy: case["proxy"].as_object().map(|p| SandboxProxy {
            http_proxy_url: text(&p["httpProxyUrl"]),
            resolv_conf_path: p.get("resolvConfPath").map(text),
        }),
        install_roots: list(&case["ctx"]["installRoots"]),
        read_only: Vec::new(),
    };
    wrap_for_profile(&list(&case["argv"]), caps, &ctx, &resolution)
}

#[test]
fn no_case_is_looser_than_the_typescript_and_every_stricter_kind_is_listed() {
    let golden = golden();
    let cases = golden["decisions"].as_array().expect("decisions");
    assert_eq!(cases.len(), 912);
    let mut looser = Vec::new();
    let mut stricter = BTreeSet::new();
    let mut plans = 0;
    for case in cases {
        let (rust, ts) = (rust_decision(case), decision_of(&case["decision"]));
        let argv = list(&case["argv"]);
        // The kind a stricter answer of this case would be.
        let kind = if case["platform"] == "win32" && case["onPath"] == true {
            HELPER.to_owned()
        } else if argv.is_empty() {
            EMPTY.to_owned()
        } else if path_covered(&argv[0], &[text(&case["ctx"]["home"])]) {
            PROGRAM_FOLDER.to_owned()
        } else {
            format!("not listed: {case}")
        };
        let verdict = match (rank(&rust).cmp(&rank(&ts)), &rust, &ts) {
            (std::cmp::Ordering::Greater, ..) => Err("it lets more through".to_owned()),
            (std::cmp::Ordering::Less, ..) => Ok(true),
            (
                _,
                SandboxDecision::Spawn {
                    plan: r,
                    disclosed: shown,
                    ..
                },
                SandboxDecision::Spawn {
                    plan: t, disclosed, ..
                },
            ) => {
                plans += 1;
                if shown == disclosed {
                    compare(t, r)
                } else {
                    Err("the disclosure differs".to_owned())
                }
            }
            // Both refuse. Today's sentence, except where the Rust refuses for a reason of its own.
            _ if rust != ts && kind != HELPER => Err("the refusal differs".to_owned()),
            _ => Ok(false),
        };
        match verdict {
            Err(why) => looser.push(format!("{why}: {case}\nRust: {rust:?}")),
            Ok(true) => drop(stricter.insert(kind)),
            Ok(false) => {}
        }
    }
    let shown = looser
        .iter()
        .take(3)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    assert!(looser.is_empty(), "looser={}:\n{shown}", looser.len());
    assert_eq!(plans, 192, "the cases where both sides start");
    let kinds: Vec<String> = stricter.into_iter().collect();
    assert_eq!(
        kinds,
        [HELPER, EMPTY, PROGRAM_FOLDER],
        "stricter={}",
        kinds.len()
    );
}

// The comparison itself must see a looser plan: each change below lets more through than the plan it is made
// from.
#[test]
fn the_comparison_calls_a_plan_looser_for_each_way_it_can_be() {
    let s = |items: &[&str]| items.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
    let plan = |cmd: &str, args: Vec<String>| SandboxPlan {
        cmd: cmd.to_owned(),
        args,
        env: Vec::new(),
    };
    let words = "--tmpfs /tmp --ro-bind-try /usr /usr --bind-try /home/u /home/u --ro-bind /home/u/lucid /home/u/lucid --bind /ws /ws --unshare-net --remount-ro / -- /opt/omp";
    let ts: Vec<String> = words.split(' ').map(str::to_owned).collect();
    let without = |drop: &[&str]| {
        let at = ts
            .windows(drop.len())
            .position(|w| w.iter().map(String::as_str).eq(drop.iter().copied()));
        let at = at.expect("the option");
        [&ts[..at], &ts[at + drop.len()..]].concat()
    };
    let with = |add: &[&str]| [s(add), ts.clone()].concat();
    let base = plan("bwrap", ts.clone());
    assert_eq!(
        compare(&base, &plan("/usr/bin/bwrap", ts.clone())),
        Ok(false)
    );
    assert_eq!(
        compare(
            &base,
            &plan(
                "/usr/bin/bwrap",
                with(&["--ro-bind", "/home/u/.bun", "/home/u/.bun"])
            )
        ),
        Ok(false)
    );
    let after_home = [
        without(&["--remount-ro", "/", "--", "/opt/omp"]),
        s(&[
            "--ro-bind",
            "/home/u/.bun",
            "/home/u/.bun",
            "--remount-ro",
            "/",
            "--",
            "/opt/omp",
        ]),
    ]
    .concat();
    assert_eq!(
        compare(&base, &plan("/usr/bin/bwrap", after_home)),
        Ok(true)
    );
    let skippable = words.replace("--ro-bind /home/u/lucid", "--ro-bind-try /home/u/lucid");
    let skippable = skippable.split(' ').map(str::to_owned).collect();
    let looser = [
        plan("/usr/bin/bwrap", skippable),
        plan("./bwrap", ts.clone()),
        plan("/usr/bin/other", ts.clone()),
        plan("/usr/bin/bwrap", without(&["--unshare-net"])),
        plan(
            "/usr/bin/bwrap",
            without(&["--ro-bind", "/home/u/lucid", "/home/u/lucid"]),
        ),
        plan("/usr/bin/bwrap", without(&["--remount-ro", "/"])),
        plan(
            "/usr/bin/bwrap",
            [
                without(&["--", "/opt/omp"]),
                s(&[
                    "--bind",
                    "/home/u/lucid/x",
                    "/home/u/lucid/x",
                    "--",
                    "/opt/omp",
                ]),
            ]
            .concat(),
        ),
        plan("/usr/bin/bwrap", with(&["--ro-bind", "/srv", "/srv"])),
        plan(
            "/usr/bin/bwrap",
            with(&["--ro-bind", "/secret", "/etc/resolv.conf"]),
        ),
        plan(
            "/usr/bin/bwrap",
            [without(&["/opt/omp"]), s(&["/opt/other"])].concat(),
        ),
        SandboxPlan {
            env: vec![("HTTP_PROXY".to_owned(), "x".to_owned())],
            ..plan("/usr/bin/bwrap", ts.clone())
        },
    ];
    for rust in &looser {
        assert!(
            compare(&base, rust).is_err(),
            "not seen as looser: {rust:?}"
        );
    }
}

#[test]
fn the_comparison_calls_a_seatbelt_profile_looser_for_each_way_it_can_be() {
    let plan = |cmd: &str, args: Vec<String>| SandboxPlan {
        cmd: cmd.to_owned(),
        args,
        env: Vec::new(),
    };
    let s = |items: &[&str]| items.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
    let profile = "(version 1)\n(allow default)\n(deny network*)\n(deny file-write-unlink (literal \"/home/u/src\"))\n(deny file-write* (subpath \"/home/u/src/lucid\"))\n(allow file-write* (subpath \"/ws\"))\n(deny file-write* (subpath \"/start\"))";
    let sb = |profile: &str| plan("sandbox-exec", s(&["-p", profile, "/opt/omp"]));
    let base = sb(profile);
    let abs = |profile: &str| SandboxPlan {
        cmd: "/usr/bin/sandbox-exec".to_owned(),
        ..sb(profile)
    };
    assert_eq!(compare(&base, &abs(profile)), Ok(false));
    assert_eq!(
        compare(
            &base,
            &abs(&format!(
                "{profile}\n(deny file-write* (subpath \"/home/u/.bun\"))"
            ))
        ),
        Ok(true)
    );
    for change in [
        profile.replace("(deny network*)", "(deny network-outbound)"),
        profile.replace("\n(deny file-write* (subpath \"/start\"))", ""),
        profile.replace("\n(deny file-write-unlink (literal \"/home/u/src\"))", ""),
        profile.replace("/home/u/src/lucid", "/home/u/src/lucid/deeper"),
        format!("{profile}\n(allow file-write* (subpath \"/home/u/src/lucid\"))"),
    ] {
        assert!(
            compare(&base, &abs(&change)).is_err(),
            "not seen as looser: {change}"
        );
    }
}
