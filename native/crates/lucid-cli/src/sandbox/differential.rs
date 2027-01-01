// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The differential test of the sandbox: the same cases through the TypeScript (the `decisions` and `linked` of
//! `native/fixtures/lucid-cli/sandbox.json`, written by `sandbox_export.ts`) and through the Rust.
//!
//! A case is looser when the Rust lets through what the TypeScript does not: a start where the TypeScript
//! refuses, a start that is not contained where the TypeScript contains it, or a plan with a network, a visible
//! path, a writable path, a mount that may be skipped or a missing rule the TypeScript's plan does not have.
//! There must be none. A case is stricter when the Rust lets less through. Its kind is read from what differs
//! (the Rust's refusal sentence, or the paths that lost access), and must be one of the listed ones.

use std::collections::BTreeSet;

use serde_json::Value;

use super::daemon::Daemons;
use super::folders::dirname;
use super::tests::{env_of, golden, list, plan_of, text};
use super::windows::{self, Requirement, Runtimes};
#[cfg(target_os = "linux")]
use super::{Backend, Resolved};
use super::{
    Located, ProfileCaps, ResolveOpts, SandboxCtx, SandboxDecision, SandboxPlan, SandboxProxy,
    resolve_backend, wrap_for_profile,
};

pub(super) const EMPTY: &str = "an empty argument list is refused";
/// The engine never gives the home folder either; only the TypeScript launcher does.
const HOME_READ: &str = "a Windows container is not given the home folder to read";
pub(super) const NO_INNER: &str =
    "a bwrap that cannot be tried for want of a `true` program is refused";
pub(super) const UNTRUSTED: &str =
    "a sandbox program only where it is not trusted to be started is refused";
pub(super) const PASSED_OVER: &str =
    "a sandbox that does not start while PATH has another program that is not run is refused";
pub(super) const PROGRAM_FOLDER: &str =
    "the folder of a program inside the home folder is read-only";

/// Whether one of `folders` holds `path`, by path parts: a backslash is part of a name, not a separator.
fn held<S: AsRef<str>>(path: &str, folders: &[S]) -> bool {
    folders
        .iter()
        .any(|f| std::path::Path::new(path).starts_with(f.as_ref()))
}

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
            // A new empty folder: none of the host's content is there.
            "--tmpfs" => out.mounts.push((value(), Access::Absent)),
            "--bind" | "--bind-try" | "--ro-bind" | "--ro-bind-try" => {
                let (from, to) = (value(), value());
                // Nothing of what was there is read through `/dev/null`.
                let access = if from == "/dev/null" {
                    Access::Absent
                } else if flag.starts_with("--ro") {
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
            "--die-with-parent" | "--unshare-user-try" => out.rest.push(flag.clone()),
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
        let covering = self.mounts.iter().rev().find(|(m, _)| held(path, &[m]));
        covering.map_or(Access::Absent, |(_, access)| *access)
    }
}

/// One file rule of a Seatbelt profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    DenyWrite,
    AllowWrite,
    /// The folder itself may not be removed or renamed.
    DenyUnlink,
    /// Neither read nor write.
    DenyAll,
    AllowAll,
}

/// What a Seatbelt profile means for reading and writing.
#[derive(Debug, Default, PartialEq, Eq)]
struct Seatbelt {
    /// The file rules in order: the later one wins, and without one everything is allowed.
    rules: Vec<(Rule, String)>,
    /// Every other line, which must be the same on both sides: the network rules, and the reading of the folder
    /// above the session's own daemon folder.
    rest: Vec<String>,
}

fn seatbelt_of(profile: &str) -> Seatbelt {
    let mut out = Seatbelt::default();
    let heads = [
        ("(deny file-write* (subpath ", Rule::DenyWrite),
        ("(allow file-write* (subpath ", Rule::AllowWrite),
        ("(deny file-write-unlink (literal ", Rule::DenyUnlink),
        ("(deny file* (subpath ", Rule::DenyAll),
        ("(allow file* (subpath ", Rule::AllowAll),
    ];
    for line in profile.split('\n') {
        let rule = heads.iter().find_map(|(head, rule)| {
            let quoted = line.strip_prefix(head)?.strip_suffix("))")?;
            Some((*rule, serde_json::from_str(quoted).expect("a quoted path")))
        });
        if let Some(rule) = rule {
            out.rules.push(rule);
        } else {
            let file_rule = line.contains("file-") || line.contains("file*");
            assert!(
                !file_rule || line.starts_with("(allow file-read* (literal "),
                "a file rule this test does not know: {line}"
            );
            out.rest.push(line.to_owned());
        }
    }
    out
}

impl Seatbelt {
    /// Whether files at `path` can be read, and written.
    fn access(&self, path: &str) -> Access {
        let rule = self.rules.iter().rev().find_map(|(rule, p)| match rule {
            Rule::DenyAll if held(path, &[p]) => Some(Access::Absent),
            Rule::DenyWrite if held(path, &[p]) => Some(Access::ReadOnly),
            Rule::AllowWrite | Rule::AllowAll if held(path, &[p]) => Some(Access::Writable),
            _ => None,
        });
        rule.unwrap_or(Access::Writable)
    }

    /// Whether the folder `path` itself can be removed or renamed: the last rule that speaks of it decides.
    fn removable(&self, path: &str) -> Access {
        let rule = self.rules.iter().rev().find_map(|(rule, p)| match rule {
            Rule::DenyUnlink if p == path => Some(Access::ReadOnly),
            Rule::DenyWrite | Rule::DenyAll if held(path, &[p]) => Some(Access::ReadOnly),
            Rule::AllowWrite | Rule::AllowAll if held(path, &[p]) => Some(Access::Writable),
            _ => None,
        });
        rule.unwrap_or(Access::Writable)
    }
}

/// Every path a rule names, and one inside each: between them, what a plan allows cannot change.
fn probes<'a>(paths: impl Iterator<Item = &'a String>) -> Vec<String> {
    paths
        .flat_map(|p| [p.clone(), format!("{p}/.differential-probe")])
        .collect()
}

/// How the Rust plan compares with the TypeScript's: `Err` with the reason when it is looser, else what the Rust
/// plan lets through less: the paths that lost access, `the network`, and `remove <folder>` for a folder that
/// can no longer be removed.
pub(super) fn compare(ts: &SandboxPlan, rust: &SandboxPlan) -> Result<Vec<String>, String> {
    let name = ts.cmd.as_str();
    if !matches!(name, "bwrap" | "sandbox-exec") {
        // Not contained: the same start, or it is looser.
        return if rust == ts {
            Ok(Vec::new())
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
    let lost = std::cell::RefCell::new(Vec::new());
    let weigh = |what: &str, rust: Access, ts: Access| match rust.cmp(&ts) {
        std::cmp::Ordering::Greater => Err(format!("{what} is {rust:?} for {ts:?}")),
        std::cmp::Ordering::Less => {
            lost.borrow_mut().push(what.to_owned());
            Ok(())
        }
        std::cmp::Ordering::Equal => Ok(()),
    };
    if name == "bwrap" {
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
        // A mount that must exist stays one, with no more access.
        let kept = |(path, access): &(String, Access)| {
            r.required.iter().any(|(p, a)| p == path && a <= access)
        };
        if let Some((path, _)) = t.required.iter().find(|m| !kept(m)) {
            return Err(format!("the mount of {path} may be skipped"));
        }
        for q in probes(t.mounts.iter().chain(&r.mounts).map(|(p, _)| p)) {
            weigh(&q, r.access(&q), t.access(&q))?;
        }
    } else {
        let (t, r) = (seatbelt_of(&ts.args[1]), seatbelt_of(&rust.args[1]));
        if r.rest != t.rest || rust.args[0] != ts.args[0] || rust.args[2..] != ts.args[2..] {
            return Err(format!(
                "the profile or the arguments differ: {:?} for {:?}",
                rust.args, ts.args
            ));
        }
        let named = || t.rules.iter().chain(&r.rules).map(|(_, p)| p);
        for q in probes(named()) {
            weigh(&q, r.access(&q), t.access(&q))?;
        }
        for q in named() {
            weigh(&format!("remove {q}"), r.removable(q), t.removable(q))?;
        }
    }
    Ok(lost.into_inner())
}

/// How much a decision lets through: a refusal least, a contained start more, a start that is not contained most.
fn rank(d: &SandboxDecision) -> u8 {
    match d {
        SandboxDecision::Refuse { .. } => 0,
        SandboxDecision::Spawn { isolated: true, .. } => 1,
        SandboxDecision::Spawn { .. } => 2,
    }
}

/// The kind of a refusal only the Rust has, read from its sentence.
fn refusal_kind(reason: &str) -> String {
    let kinds = [
        ("there is no program to start", EMPTY),
        ("no `true` program", NO_INNER),
        ("was found only at", UNTRUSTED),
        ("which this program does not run", PASSED_OVER),
    ];
    let known = kinds.iter().find(|(part, _)| reason.contains(part));
    known.map_or_else(
        || format!("not listed: {reason}"),
        |(_, kind)| (*kind).to_owned(),
    )
}

/// The kind of a plan that lets less through, read from what it lost: everything lost must lie in one of the
/// `program_folders`, or be the removal of a folder on the way to one.
fn plan_kind(lost: &[String], program_folders: &[String]) -> String {
    let listed = lost.iter().all(|what| match what.strip_prefix("remove ") {
        Some(folder) => program_folders.iter().any(|p| held(p, &[folder])),
        None => held(what, program_folders),
    });
    if listed && !program_folders.is_empty() {
        PROGRAM_FOLDER.to_owned()
    } else {
        format!("not listed: {lost:?}")
    }
}

/// How the Rust's decision compares with the TypeScript's: `Err` with the reason when it is looser, else the
/// kind of what it lets through less, `None` when they let the same through.
pub(super) fn judge(
    ts: &SandboxDecision,
    rust: &SandboxDecision,
    program_folders: &[String],
) -> Result<Option<String>, String> {
    use SandboxDecision::{Refuse, Spawn};
    match (ts, rust) {
        _ if rank(rust) > rank(ts) => Err("it lets more through".to_owned()),
        (Spawn { .. }, Refuse { reason }) => Ok(Some(refusal_kind(reason))),
        (Refuse { reason: t }, Refuse { reason: r }) if t == r => Ok(None),
        // Both refuse, the Rust with a sentence of its own: only for a refusal the TypeScript does not have.
        (Refuse { .. }, Refuse { reason }) => match refusal_kind(reason) {
            kind if kind.starts_with("not listed") => Err(format!("the refusal differs: {reason}")),
            kind => Ok(Some(kind)),
        },
        (
            Spawn {
                plan: t,
                disclosed: td,
                ..
            },
            Spawn {
                plan: r,
                disclosed: rd,
                ..
            },
        ) => {
            if rank(rust) < rank(ts) {
                return Ok(Some(
                    "not listed: contained where the TypeScript is not".to_owned(),
                ));
            }
            if td != rd {
                return Err("the disclosure differs".to_owned());
            }
            let lost = compare(t, r)?;
            Ok((!lost.is_empty()).then(|| plan_kind(&lost, program_folders)))
        }
        (Refuse { .. }, Spawn { .. }) => unreachable!("a start lets more through than a refusal"),
    }
}

/// Takes the home folder from what the helper is told to give, and says whether it was there.
fn without_home(decision: &mut SandboxDecision, home: &str) -> bool {
    let SandboxDecision::Spawn { plan, .. } = decision else {
        return false;
    };
    let given = ["--home".to_owned(), home.to_owned()];
    let Some(at) = plan.args.windows(2).position(|w| w == given) else {
        return false;
    };
    plan.args.drain(at..at + 2);
    true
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

fn ctx_of(case: &Value) -> SandboxCtx {
    SandboxCtx {
        workspace: text(&case["ctx"]["workspace"]),
        start_folder: Some(text(&case["ctx"]["startFolder"])),
        home: text(&case["ctx"]["home"]),
        proxy: case["proxy"].as_object().map(|p| SandboxProxy {
            http_proxy_url: text(&p["httpProxyUrl"]),
            resolv_conf_path: p.get("resolvConfPath").map(text),
        }),
        install_roots: list(&case["ctx"]["installRoots"]),
        read_only: Vec::new(),
        hidden: Vec::new(),
        engine_files: None,
        daemons: Daemons::find(&env_of(case), &text(&case["ctx"]["home"])),
        daemon_dir: case["ctx"].get("daemonDir").map(text),
        windows: super::win_grants::WindowsGrants::default(),
    }
}

fn caps_of(case: &Value) -> ProfileCaps {
    ProfileCaps {
        can_write: case["caps"]["canWrite"] == true,
        can_exec: case["caps"]["canExec"] == true,
        can_network: case["caps"]["canNetwork"] == true,
    }
}

/// The Rust's decision of one case. The host state of the case says where the sandbox program and `true` are and
/// which of them work; the TypeScript was told only that the program is on PATH and whether the first one there
/// works.
fn rust_decision(case: &Value) -> SandboxDecision {
    let (on_path, works) = (case["onPath"] == true, case["works"] == true);
    let host = text(&case["host"]);
    let home = text(&case["ctx"]["home"]);
    let own = |bin: &str| format!("{home}/.local/bin/{bin}");
    let trusted = |bin: &str, passed_over: Option<String>| Located::At {
        path: format!("/usr/bin/{bin}"),
        passed_over,
    };
    let locate = |bin: &str| match host.as_str() {
        "missing" => Located::Missing,
        "relative" => Located::Untrusted(format!("bin/{bin}")),
        "in home" => Located::Untrusted(own(bin)),
        "no true" if bin == "true" => Located::Missing,
        "own first, trusted broken" if bin != "true" => trusted(bin, Some(own(bin))),
        "own true first" if bin == "true" => trusted(bin, Some(own(bin))),
        _ => trusted(bin, None),
    };
    assert_eq!(on_path, host != "missing", "{case}");
    let no_inner = || None;
    // Whether the sandbox starts, for the program it is started with: the Rust's is the trusted one, which in
    // these two states is not the one that works.
    let probe = |program: &str| match host.as_str() {
        "own first, trusted broken" => !program.starts_with("/usr/bin/"),
        "own true first" => false,
        _ => works,
    };
    let resolution = if case["platform"] == "win32" {
        // The helper of the installation, where the TypeScript takes the one on PATH.
        let found = Runtimes {
            mxc: Err(None),
            helper: on_path
                .then(|| r"C:\tools\lucid-appcontainer.exe".to_owned())
                .ok_or(None),
            untrusted: None,
        };
        let required = if case["requireIsolation"] == true {
            Requirement::Isolation
        } else {
            Requirement::None
        };
        windows::resolve(&found, &|_| Ok(()), &|_| works, required)
    } else {
        resolve_backend(&ResolveOpts {
            platform: &text(&case["platform"]),
            require_isolation: case["requireIsolation"] == true,
            locate: &locate,
            probe: Some(&probe),
            inner_program: (host == "no true").then_some(&no_inner),
        })
    };
    wrap_for_profile(
        &list(&case["argv"]),
        caps_of(case),
        &ctx_of(case),
        &resolution,
    )
}

#[test]
fn no_case_is_looser_than_the_typescript_and_every_stricter_kind_is_listed() {
    let golden = golden();
    let cases = golden["decisions"].as_array().expect("decisions");
    assert_eq!(cases.len(), 1612);
    let with = |key: fn(&Value) -> &Value| cases.iter().filter(|c| !key(c).is_null()).count();
    assert_eq!(with(|c| &c["env"]), 88, "the cases with variables");
    assert_eq!(
        with(|c| &c["ctx"]["daemonDir"]),
        44,
        "the cases with a folder of the session's own"
    );
    let mut looser = Vec::new();
    let mut stricter = BTreeSet::new();
    let mut plans = 0;
    for case in cases {
        let (rust, mut ts) = (rust_decision(case), decision_of(&case["decision"]));
        if without_home(&mut ts, &text(&case["ctx"]["home"])) {
            stricter.insert(HOME_READ.to_owned());
        }
        if rank(&rust) > 0 && rank(&ts) > 0 {
            plans += 1;
        }
        // The folder of the program, when it lies inside the home folder.
        let home = text(&case["ctx"]["home"]);
        let program = list(&case["argv"]).into_iter().next().unwrap_or_default();
        let folders: Vec<String> = Some(dirname(&program).to_owned())
            .filter(|folder| held(folder, &[&home]))
            .into_iter()
            .collect();
        match judge(&ts, &rust, &folders) {
            Err(why) => looser.push(format!("{why}: {case}\nRust: {rust:?}")),
            Ok(Some(kind)) => drop(stricter.insert(kind)),
            Ok(None) => {}
        }
    }
    let shown = looser
        .iter()
        .take(3)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    assert!(looser.is_empty(), "looser={}:\n{shown}", looser.len());
    assert_eq!(plans, 312, "the cases where both sides start");
    let listed: BTreeSet<String> = [
        EMPTY,
        HOME_READ,
        NO_INNER,
        UNTRUSTED,
        PASSED_OVER,
        PROGRAM_FOLDER,
    ]
    .map(str::to_owned)
    .into();
    assert_eq!(stricter, listed, "stricter={}", stricter.len());
}

/// The layout of `sandbox_export.ts` with links: the home folder is a link, the program is a link to a file
/// elsewhere in the home folder, and LUCID's folder is named by a link too. Beside it what `covered` needs: a key
/// folder in the engine folder with a link to it, a home with a file where the engine folder goes and one with a
/// link there. Made again when it is gone, and left in place: another run of this test or of the exporter may be
/// using it.
#[cfg(target_os = "linux")]
fn linked_layout() -> &'static str {
    use std::os::unix::fs::symlink;
    const ROOT: &str = "/tmp/lucid-cli-sandbox-links";
    for dir in [
        "disk/u/src/lucid",
        "disk/u/tools",
        "disk/u/proj",
        "disk/u/.bun/bin",
        "disk/u/start",
        "ws",
        "disk/u/.lucid-engine/0123456789abcdef",
        "file-home",
        "link-home",
    ] {
        std::fs::create_dir_all(format!("{ROOT}/{dir}")).expect("folder");
    }
    for file in ["disk/u/tools/omp", "file-home/.lucid-engine"] {
        let file = format!("{ROOT}/{file}");
        if !std::path::Path::new(&file).exists() {
            std::fs::write(&file, "").expect("file");
        }
    }
    for (to, at) in [
        ("disk/u", "home"),
        ("disk/u/src/lucid", "lucid"),
        ("../../tools/omp", "disk/u/.bun/bin/omp"),
        ("disk/u/.lucid-engine/0123456789abcdef", "inside"),
        ("../disk/u/tools", "link-home/.lucid-engine"),
        ("disk", "disk-link"),
    ] {
        match symlink(to, format!("{ROOT}/{at}")) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => panic!("link {at}: {e}"),
            _ => {}
        }
    }
    ROOT
}

// Starts over home folders that are on disk, which hold the folder of the engines' token files: what
// wrap_for_profile decides is what the TypeScript decides, byte for byte, but for the home folder that no Windows
// container is given.
#[cfg(target_os = "linux")]
#[test]
fn a_start_that_covers_the_engine_folder_is_the_typescripts_byte_for_byte() {
    linked_layout();
    let golden = golden();
    let cases = golden["covered"].as_array().expect("covered");
    assert_eq!(cases.len(), 45);
    let mut compared = 0;
    for case in cases {
        let backend = match case["backend"].as_str() {
            Some("bwrap") => super::Backend::Bwrap(super::bwrap::PROGRAM.to_owned()),
            Some("seatbelt") => super::Backend::Seatbelt(super::seatbelt::PROGRAM.to_owned()),
            Some("appcontainer") => {
                super::Backend::AppContainer(r"C:\tools\lucid-appcontainer.exe".to_owned())
            }
            other => panic!("backend {other:?}"),
        };
        let resolution = Ok(Resolved::new(backend));
        let argv = list(&case["argv"]);
        let rust = wrap_for_profile(&argv, caps_of(case), &ctx_of(case), &resolution);
        let mut theirs = decision_of(&case["decision"]);
        without_home(&mut theirs, &text(&case["ctx"]["home"]));
        assert_eq!(rust, theirs, "{case}");
        compared += 1;
    }
    assert_eq!(compared, 45);
}

/// The homes of `sandbox_export.ts` whose env files and links decide, made like [`linked_layout`].
#[cfg(target_os = "linux")]
fn files_layout() {
    let files = format!("{}/files", linked_layout());
    let at = |rel: &str| format!("{files}/{rel}");
    for dir in [
        "lucid",
        "state/omp",
        "away",
        "root",
        "told/.omp",
        "state/.omp/profiles/work/agent",
        "daemons-link/.omp/run",
        "omp-link",
        "omp-there",
        "fold/.omp/run/daemon/sub",
    ] {
        std::fs::create_dir_all(at(dir)).expect("folder");
    }
    for (file, line) in [
        ("root/.env", "PI_CONFIG_DIR=.pi\n".to_owned()),
        (
            "told/.omp/.env",
            format!("OMP_DAEMON_DIR={}\n", at("told/.omp/run/contained/x")),
        ),
        (
            "state/.omp/profiles/work/agent/.env",
            format!("XDG_STATE_HOME={}\n", at("state")),
        ),
        (
            "fold/.env",
            format!("OMP_DAEMON_DIR={}\n", at("fold/link/../x")),
        ),
    ] {
        std::fs::write(at(file), line).expect("env file");
    }
    for (to, link) in [
        ("../../../away", "daemons-link/.omp/run/daemons"),
        ("../omp-there", "omp-link/.omp"),
        (".omp/run/daemon/sub", "fold/link"),
    ] {
        match std::os::unix::fs::symlink(to, at(link)) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => panic!("link {link}: {e}"),
            _ => {}
        }
    }
}

// What the env files of a home and the links in it say: the decisions equal the TypeScript's for the same
// folders on disk, under both backends.
#[cfg(target_os = "linux")]
#[test]
fn with_env_files_and_links_on_disk_no_decision_is_looser_than_the_typescripts() {
    files_layout();
    let golden = golden();
    let cases = golden["files"].as_array().expect("files");
    assert_eq!(cases.len(), 12);
    for case in cases {
        let bwrap = case["platform"] == "linux";
        let backend = if bwrap {
            Backend::Bwrap("/usr/bin/bwrap".to_owned())
        } else {
            Backend::Seatbelt("/usr/bin/sandbox-exec".to_owned())
        };
        let resolution = Ok(Resolved::new(backend));
        let argv = list(&case["argv"]);
        let rust = wrap_for_profile(&argv, caps_of(case), &ctx_of(case), &resolution);
        let kind = judge(&decision_of(&case["decision"]), &rust, &[])
            .unwrap_or_else(|why| panic!("looser, {why}: {case}\nRust: {rust:?}"));
        assert_eq!(kind, None, "{case}");
    }
}

// Real paths that differ from the names: the plans for a home folder that is a link, a program that is a link,
// and LUCID's folder named through a link are compared with the TypeScript's for the same folders on disk.
#[cfg(target_os = "linux")]
#[test]
fn with_links_on_disk_no_plan_is_looser_than_the_typescripts() {
    let root = linked_layout();
    let golden = golden();
    let cases = golden["linked"].as_array().expect("linked");
    assert_eq!(cases.len(), 28);
    // Where the program of the cases inside the home folder is, by every name it has.
    let folders: Vec<String> = [
        "home/.bun/bin",
        "disk/u/.bun/bin",
        "home/tools",
        "disk/u/tools",
    ]
    .iter()
    .map(|f| format!("{root}/{f}"))
    .collect();
    let (mut equal, mut stricter) = (0, 0);
    for case in cases {
        let (ctx, argv) = (ctx_of(case), list(&case["argv"]));
        let in_home = argv[0].starts_with(root);
        for (ts, rust) in [
            (
                plan_of(&case["bwrap"]),
                super::bwrap::wrap("/usr/bin/bwrap", &argv, caps_of(case), &ctx),
            ),
            (
                plan_of(&case["seatbelt"]),
                super::seatbelt::wrap("/usr/bin/sandbox-exec", &argv, caps_of(case), &ctx),
            ),
        ] {
            let lost = compare(&ts, &rust)
                .unwrap_or_else(|why| panic!("looser, {why}: {case}\nRust: {rust:?}"));
            if lost.is_empty() {
                assert!(
                    !in_home,
                    "the program's folder is writable: {case}\nRust: {rust:?}"
                );
                assert_eq!(rust.args, ts.args, "{case}");
                equal += 1;
            } else {
                assert_eq!(plan_kind(&lost, &folders), PROGRAM_FOLDER, "{case}");
                // The program cannot be replaced: not its real folder (by the name under the home folder in the
                // bwrap mounts, by the real one in a Seatbelt rule), nor the folder of a link to it.
                let by = usize::from(ts.cmd == "sandbox-exec");
                let mut protected = vec![&folders[2 + by]];
                if argv[0].contains("/.bun/") {
                    protected.push(&folders[by]);
                }
                for folder in protected {
                    let folder = std::slice::from_ref(folder);
                    assert!(lost.iter().any(|p| held(p, folder)), "{folder:?}: {lost:?}");
                }
                stricter += 1;
            }
        }
    }
    assert_eq!((equal, stricter), (20, 36));
}
