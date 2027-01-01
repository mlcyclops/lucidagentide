// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What this program hands omp in each mode, compared with what the TypeScript launcher handed it.
//!
//! `native/fixtures/lucid-cli/run/<mode>.json` is written by `native/fixtures/lucid-cli/export_run.ts`: the
//! arguments and environment `lucid` was started with, what stood in for the scanner, the sandbox, the proxy
//! and the engine, and what came of it (the spawned command, its environment as the difference to the one given,
//! its working folder, the lines on stderr and the exit code). Paths in the files are placeholders. A test here
//! builds the same folders ([`World`]), fills the placeholders in ([`Case`]), runs the mode ([`launch`]) and
//! compares what it saw, with the placeholders back in ([`normalised`]), with the file.
//!
//! The run is `lucid_cli::run` with the test's own scanner, sandbox, proxy, engine and spawn behind its `Host`.
//! This program may refuse or protect more than the TypeScript launcher and never less: [`judge`] sorts every
//! difference into one of the kinds this program is known to be stricter in, or counts it as looser, and
//! [`this_program_is_never_looser_than_the_typescript_launcher`] fails on the first looser one.
#![cfg(unix)]

#[path = "../../lucid-base/tests/support/exec_file.rs"]
mod exec_file;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::symlink;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use lucid_cli::cli::{Mode, mode};
use lucid_cli::policy::{EngineKind, cli_master_session};
use lucid_cli::preflight::resolve_scanner_env;
use lucid_cli::repo::Env;
use lucid_cli::run::{Engine, Host, run_argv};
use lucid_cli::sandbox::win_grants::WindowsGrants;
use lucid_cli::sandbox::{Located, ResolveOpts, SandboxProxy, resolve_backend};
use lucid_cli::signals::Ended;
use serde_json::{Map, Value, json};

/// The golden files.
const RUN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/lucid-cli/run");
/// `harness/omp` of this checkout: the files the fixture repo holds.
const OMP_FILES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../harness/omp");
/// The checkout.
const CHECKOUT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");
/// The name Node has for this platform, which the TypeScript prints in one line.
const PLATFORM: &str = if cfg!(target_os = "macos") {
    "darwin"
} else {
    "linux"
};
/// The start of the session's lines on stderr: the TypeScript's, and this program's (ADR-R012 point 10).
const SESSION_PREFIX: (&str, &str) = ("[lucid tui] ", "[lucid] ");

/// The folders a case runs in: a fixture repo, a home folder with the start folder and the Bun in it, and a
/// workspace. They lie as `export_run.ts` lays them out, because the sandbox arguments depend on which folder
/// holds which. Removed when dropped.
struct World {
    root: String,
    repo: String,
    home: String,
    ws: String,
    start: String,
    bun: String,
}

impl World {
    /// A fresh world for `name`, with the repo and the workspace as the stubs of its case lay them out.
    fn new(name: &str, stubs: &Stubs) -> Self {
        // Two tests may be at one case at a time, as threads or as processes.
        static WORLDS: AtomicU32 = AtomicU32::new(0);
        let (pid, n) = (std::process::id(), WORLDS.fetch_add(1, Ordering::Relaxed));
        let root =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("golden-run-{name}-{pid}-{n}"));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("world folder");
        let root = root.canonicalize().expect("world folder");
        let root = root.to_str().expect("UTF-8 path").to_owned();
        // Under /tmp the sandbox binds LUCID's own folders a second way, which the golden files do not have.
        assert!(
            !root.starts_with("/tmp/"),
            "the build folder lies under /tmp: {root}"
        );
        let home = format!("{root}/home");
        let world = Self {
            repo: format!("{root}/repo"),
            ws: format!("{root}/ws"),
            start: format!("{home}/data/omp-start"),
            bun: format!("{home}/.bun/bin/bun"),
            home,
            root,
        };
        world.build(stubs);
        world
    }

    /// The folders and files, as `export_run.ts` makes them. The start folder is the launcher's to make.
    fn build(&self, stubs: &Stubs) {
        let (repo, home) = (&self.repo, &self.home);
        let omp = format!("{repo}/harness/omp");
        let dist = format!("{repo}/node_modules/@oh-my-pi/pi-coding-agent/dist");
        let bins = format!("{repo}/node_modules/.bin");
        for dir in [&omp, &dist, &bins, &self.ws] {
            std::fs::create_dir_all(dir).expect("fixture folder");
        }
        for dir in ["data", "bin", ".bun/bin"] {
            std::fs::create_dir_all(format!("{home}/{dir}")).expect("home folder");
        }
        for file in std::fs::read_dir(OMP_FILES).expect("harness/omp") {
            let file = file.expect("harness/omp entry");
            if file.file_type().expect("file type").is_file() {
                let name = file.file_name();
                std::fs::copy(file.path(), Path::new(&omp).join(name))
                    .expect("copy of harness/omp");
            }
        }
        // omp as the package manager installs it: a script that names Bun, and a link to it.
        let cli = format!("{dist}/cli.js");
        let shell = if stubs.plain_omp {
            "#!/bin/sh\n"
        } else {
            "#!/usr/bin/env bun\n"
        };
        for (file, text) in [(&cli, shell), (&self.bun, "")] {
            exec_file::executable(file, text);
        }
        symlink(
            "../@oh-my-pi/pi-coding-agent/dist/cli.js",
            format!("{bins}/omp"),
        )
        .expect("omp link");
        for file in &stubs.absent {
            std::fs::remove_file(format!("{repo}/{file}")).expect("absent file");
        }
        for (file, text) in &stubs.files {
            std::fs::write(format!("{}/{file}", self.ws), text).expect("workspace file");
        }
    }

    /// Placeholder and path, the longer path first: the start folder and the Bun lie in the home folder.
    fn pairs(&self) -> [(&'static str, &str); 5] {
        [
            ("<start>", &self.start),
            ("<bun>", &self.bun),
            ("<repo>", &self.repo),
            ("<ws>", &self.ws),
            ("<home>", &self.home),
        ]
    }

    /// `text` of a golden file with this world's paths and this platform's name in it.
    fn expand(&self, text: &str) -> String {
        let text = text.replace("<platform>", PLATFORM);
        self.pairs()
            .iter()
            .fold(text, |text, (name, path)| text.replace(name, path))
    }

    /// `text` as a golden file has it: placeholders for this world's paths and this platform's name.
    fn placeholders(&self, text: &str) -> String {
        let text = self
            .pairs()
            .iter()
            .fold(text.to_owned(), |text, (name, path)| {
                text.replace(path, name)
            });
        text.replace(&format!("platform ({PLATFORM})"), "platform (<platform>)")
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// `value` with every string in it, keys aside, passed through `change`.
fn with_strings(value: &Value, change: &dyn Fn(&str) -> String) -> Value {
    match value {
        Value::String(text) => Value::String(change(text)),
        Value::Array(items) => items.iter().map(|v| with_strings(v, change)).collect(),
        Value::Object(fields) => fields
            .iter()
            .map(|(name, v)| (name.clone(), with_strings(v, change)))
            .collect::<Map<_, _>>()
            .into(),
        other => other.clone(),
    }
}

/// What the sandbox of a case is.
#[derive(Debug, PartialEq, Eq)]
enum Sandbox {
    /// No bwrap on PATH: omp starts as it is, and a line says so.
    None,
    /// A working bwrap.
    Bwrap,
    /// No bwrap, and the managed policy requires isolation.
    Required,
    /// A bwrap that fails its probe.
    Broken,
    /// A bwrap that fails its probe, and the managed policy requires isolation.
    BrokenRequired,
}

/// What stands in for the things a run would start, ask or reach.
#[derive(Debug)]
struct Stubs {
    /// The scanner probe: passes, or fails with this reason.
    preflight: Result<(), String>,
    /// Files of the fixture repo that are not there.
    absent: Vec<String>,
    sandbox: Sandbox,
    /// The port the egress proxy listens on; `None` when it does not come up (or is not asked for).
    proxy: Option<u16>,
    /// The engine's answer to the attach (`clientId`, `env`, `capabilities`); `None` when no engine is found and
    /// none starts.
    engine: Option<Value>,
    /// omp's script names a shell instead of Bun.
    plain_omp: bool,
    /// Files of the workspace: path to text.
    files: Env,
    /// The child's exit code; `None` when it does not start.
    child: Option<i32>,
}

/// One mode as `lucid` is started in it, with this world's paths.
#[derive(Debug)]
struct Case {
    mode: String,
    /// The arguments after the program name.
    argv: Vec<String>,
    /// The environment `lucid` is started with.
    env: Env,
    /// The working folder `lucid` is started in.
    cwd: String,
    stubs: Stubs,
}

/// The golden file of `mode`, as written.
fn golden(mode: &str) -> Value {
    let file = format!("{RUN}/{mode}.json");
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{file}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{file}: {e}"))
}

fn strings(value: &Value) -> Vec<String> {
    let items = value.as_array().expect("a list");
    items
        .iter()
        .map(|v| v.as_str().expect("a string").to_owned())
        .collect()
}

fn string_map(value: &Value) -> Env {
    let fields = value.as_object().expect("an object");
    fields
        .iter()
        .map(|(name, v)| (name.clone(), v.as_str().expect("a string").to_owned()))
        .collect()
}

/// The stubs of a golden file.
fn stubs(file: &Value) -> Stubs {
    let stubs = &file["stubs"];
    let sandbox = match stubs["sandbox"].as_str() {
        Some("none") => Sandbox::None,
        Some("bwrap") => Sandbox::Bwrap,
        Some("required") => Sandbox::Required,
        Some("broken") => Sandbox::Broken,
        Some("broken_required") => Sandbox::BrokenRequired,
        other => panic!("sandbox {other:?}"),
    };
    let port = stubs["proxy"].as_u64();
    Stubs {
        preflight: stubs["preflight"]
            .as_str()
            .map_or(Ok(()), |why| Err(why.to_owned())),
        absent: strings(&stubs["absent"]),
        sandbox,
        proxy: port.map(|p| u16::try_from(p).expect("a port")),
        engine: Some(stubs["engine"].clone()).filter(|reply| !reply.is_null()),
        plain_omp: stubs["plainOmp"].as_bool().expect("plainOmp"),
        files: string_map(&stubs["files"]),
        child: match &stubs["child"] {
            Value::String(end) if end == "error" => None,
            code => Some(i32::try_from(code.as_i64().expect("child")).expect("an exit code")),
        },
    }
}

/// The world of the golden file `file` under the name `name`, and its case with the world's paths filled in.
fn case_in_world(name: &str, file: &Value) -> (World, Case) {
    let world = World::new(name, &stubs(file));
    let filled = with_strings(file, &|text| world.expand(text));
    let case = Case {
        mode: filled["mode"].as_str().expect("mode").to_owned(),
        argv: strings(&filled["argv"]),
        env: string_map(&filled["env"]),
        cwd: filled["cwd"].as_str().expect("cwd").to_owned(),
        stubs: stubs(&filled),
    };
    (world, case)
}

/// The child a run started.
#[derive(Debug)]
struct Spawned {
    cmd: String,
    args: Vec<String>,
    cwd: String,
    env: Env,
}

/// What a run did.
#[derive(Debug)]
struct Observed {
    /// The stubs in the order they were called: `preflight`, `attach` (an engine was asked for), `proxy`,
    /// `spawn`, `detach`.
    calls: Vec<String>,
    /// `None` when nothing was started.
    spawn: Option<Spawned>,
    /// Everything written to stderr.
    stderr: String,
    exit: i32,
}

/// The environment `to` as its difference to `from`: the names that are new, the ones whose value changed, and
/// the ones that are gone with the value they had.
fn difference(from: &Env, to: &Env) -> Value {
    let mut set = BTreeMap::new();
    let mut changed = BTreeMap::new();
    for (name, value) in to {
        match from.get(name) {
            None => {
                set.insert(name, json!(value));
            }
            Some(before) if before != value => {
                changed.insert(name, json!({ "from": before, "to": value }));
            }
            Some(_) => {}
        }
    }
    let removed: BTreeMap<_, _> = from.iter().filter(|(n, _)| !to.contains_key(*n)).collect();
    json!({ "set": set, "changed": changed, "removed": removed })
}

/// The environment a difference of a golden file gives when applied to `from`.
fn applied(from: &Env, difference: &Value) -> Env {
    let mut env = from.clone();
    env.extend(string_map(&difference["set"]));
    for (name, change) in difference["changed"].as_object().expect("changed") {
        env.insert(name.clone(), change["to"].as_str().expect("to").to_owned());
    }
    for name in difference["removed"].as_object().expect("removed").keys() {
        env.remove(name);
    }
    env
}

/// `seen` in the form of a golden file's `calls`, `spawn`, `stderr` and `exit`: the environment as its difference
/// to the case's, stderr as lines, placeholders for the world's paths.
fn normalised(seen: &Observed, case: &Case, world: &World) -> Value {
    let spawn = seen.spawn.as_ref().map(|s| {
        json!({ "cmd": s.cmd, "args": s.args, "cwd": s.cwd, "env": difference(&case.env, &s.env) })
    });
    let lines: Vec<&str> = seen.stderr.lines().collect();
    let all = json!({ "calls": seen.calls, "spawn": spawn, "stderr": lines, "exit": seen.exit });
    with_strings(&all, &|text| world.placeholders(text))
}

/// A line of the TypeScript's stderr as this program writes it. The TypeScript prints a start that fails with
/// JavaScript's `Error: ` before the system's words.
fn own_prefix(line: &str) -> String {
    let (theirs, own) = SESSION_PREFIX;
    let line = line.replace("failed to launch omp: Error: ", "failed to launch omp: ");
    match line.strip_prefix(theirs) {
        Some(rest) => format!("{own}{rest}"),
        None => line,
    }
}

/// What a golden file expects of this program: its `calls`, `spawn`, `stderr` and `exit`, with the session's
/// lines starting as this program starts them.
fn expected(file: &Value) -> Value {
    let lines: Vec<String> = strings(&file["stderr"])
        .iter()
        .map(|l| own_prefix(l))
        .collect();
    json!({ "calls": file["calls"], "spawn": file["spawn"], "stderr": lines, "exit": file["exit"] })
}

/// The folder the stand-in sandbox program is found in.
const PROGRAMS: &str = "/usr/bin";

/// The engine a case's stub stands for, as the attach hands it to the run: the reply's variables, what the
/// session loads for the reply's capabilities, and the line the attach prints for that kind of engine. The
/// attach itself is compared with the TypeScript in `tests/engine.rs`.
fn engine<'a>(reply: &Value, detach: Box<dyn FnMut() + 'a>) -> Engine<'a> {
    let can = |name: &str| reply["capabilities"][name] == json!(true);
    let kind = EngineKind {
        window: can("browser"),
        creator: can("creator"),
        code_graph: can("codeGraphAgent"),
    };
    let notice = if kind.window {
        "[lucid] request_secret is off in the terminal: its dialog shows only in a desktop chat turn\n"
    } else {
        "[lucid] engine is headless: browser and request_secret tools are off\n"
    };
    Engine {
        env: string_map(&reply["env"]),
        session: cli_master_session(kind).session,
        notices: vec![notice.to_owned()],
        detach,
    }
}

/// Runs `case` in `world` with this crate's launcher, its spawn, scanner probe, sandbox, proxy and engine replaced
/// as `case.stubs` says, and returns what it did.
fn launch(case: &Case, world: &World) -> Observed {
    let calls = RefCell::new(Vec::new());
    let call = |name: &str| calls.borrow_mut().push(name.to_owned());
    let spawned = RefCell::new(None);
    let stubs = &case.stubs;
    let host = Host {
        repo: &world.repo,
        home: &world.home,
        cwd: &case.cwd,
        data_root: None,
        probe: &|env| {
            call("preflight");
            // The launcher's own step before the probe, which the exporter runs too.
            resolve_scanner_env(env, &world.repo, &world.home)?;
            stubs.preflight.clone()
        },
        attach: &|_, err| {
            call("attach");
            let Some(reply) = &stubs.engine else {
                let line = "[lucid] engine unavailable (no engine running and a headless one did not start); starting without engine-backed tools\n";
                err.write_all(line.as_bytes()).expect("stderr");
                return Ok(None);
            };
            Ok(Some(engine(reply, Box::new(|| call("detach")))))
        },
        watch: &|| {},
        sandbox: &|_| {
            resolve_backend(&ResolveOpts {
                platform: "linux",
                require_isolation: matches!(
                    stubs.sandbox,
                    Sandbox::Required | Sandbox::BrokenRequired
                ),
                locate: &|name| {
                    if matches!(stubs.sandbox, Sandbox::None | Sandbox::Required) {
                        Located::Missing
                    } else {
                        Located::At {
                            path: format!("{PROGRAMS}/{name}"),
                            passed_over: None,
                        }
                    }
                },
                probe: Some(&|_| stubs.sandbox == Sandbox::Bwrap),
                inner_program: None,
            })
        },
        grants: &|_| Ok(WindowsGrants::default()),
        boots: &|_| Ok(()),
        proxy: &|| {
            call("proxy");
            stubs.proxy.map(|port| SandboxProxy {
                http_proxy_url: format!("http://127.0.0.1:{port}"),
                resolv_conf_path: None,
            })
        },
        spawn: &|launch| {
            call("spawn");
            *spawned.borrow_mut() = Some(Spawned {
                cmd: launch.cmd.clone(),
                args: launch.args.clone(),
                cwd: launch.cwd.clone(),
                env: launch.env.clone(),
            });
            stubs
                .child
                .map(Ended::Code)
                .ok_or_else(|| std::io::Error::other("fixture spawn error"))
        },
    };
    let mut stderr = Vec::new();
    let exit = run_argv(&case.argv, case.env.clone(), &host, &mut stderr);
    Observed {
        calls: calls.into_inner(),
        spawn: spawned.into_inner(),
        stderr: String::from_utf8(stderr).expect("stderr is text"),
        exit,
    }
}

/// How this program differs from the TypeScript launcher in one mode.
#[derive(Debug, Default)]
struct Judged {
    /// The kinds of difference in which this program refuses or protects more.
    stricter: BTreeSet<&'static str>,
    /// Every other difference: this program does something the TypeScript launcher does not, or the two
    /// differ in a way no stricter kind explains.
    looser: Vec<String>,
}

/// The folders `args` mount onto themselves with `flag`.
fn mounts<'a>(args: &'a [Value], flag: &str) -> BTreeSet<&'a str> {
    let onto_itself = |at: &usize| args[*at] == json!(flag) && args.get(at + 1) == args.get(at + 2);
    let at = (0..args.len()).filter(onto_itself);
    at.filter_map(|i| args[i + 1].as_str()).collect()
}

/// The arguments of the sandbox program without the mounts this program adds: a `--ro-bind` of a folder onto
/// itself that `theirs` does not have but shows inside a mount of its own, and the `--bind` of a folder above such a one onto itself, inside a folder
/// `theirs` mounts writable. That second mount opens nothing: it keeps the folder in its place, so the read-only
/// one inside cannot be moved away. `None` when nothing was added.
fn without_added_mounts(ours: &[Value], theirs: &[Value]) -> Option<Vec<Value>> {
    let inside = |p: &str, folder: &str| {
        p.strip_prefix(folder)
            .is_some_and(|rest| rest.starts_with('/'))
    };
    let known = mounts(theirs, "--ro-bind");
    let mut writable = mounts(theirs, "--bind");
    writable.extend(mounts(theirs, "--bind-try"));
    // A read-only mount adds protection only where the TypeScript shows the folder already; anywhere else it
    // opens the folder.
    let mut visible = writable.clone();
    visible.extend(&known);
    let read_only: Vec<&str> = mounts(ours, "--ro-bind")
        .difference(&known)
        .copied()
        .filter(|p| visible.iter().any(|v| p == v || inside(p, v)))
        .collect();
    let kept_in_place: Vec<&str> = mounts(ours, "--bind")
        .into_iter()
        .filter(|p| !writable.contains(p))
        .filter(|p| writable.iter().any(|w| inside(p, w)))
        .filter(|p| read_only.iter().any(|r| inside(r, p)))
        .collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < ours.len() {
        let path = ours.get(i + 1).and_then(Value::as_str).unwrap_or("");
        let onto_itself = ours.get(i + 1) == ours.get(i + 2);
        let added = onto_itself
            && ((ours[i] == json!("--ro-bind") && read_only.contains(&path))
                || (ours[i] == json!("--bind") && kept_in_place.contains(&path)));
        if added {
            i += 3;
        } else {
            out.push(ours[i].clone());
            i += 1;
        }
    }
    (out.len() != ours.len()).then_some(out)
}

/// Sorts the differences between what this program did (`seen`) and what the TypeScript launcher did (`want`),
/// both in the form of a golden file.
fn judge(seen: &Value, want: &Value) -> Judged {
    let mut judged = Judged::default();
    let (ours, theirs) = (&seen["spawn"], &want["spawn"]);
    if theirs.is_null() != ours.is_null() {
        if theirs.is_null() {
            let what = "omp was started where the TypeScript launcher refuses";
            judged.looser.push(what.to_owned());
        } else {
            judged
                .stricter
                .insert("refused where the TypeScript launcher starts omp");
        }
        return judged;
    }
    for part in ["exit", "stderr", "calls"] {
        if seen[part] != want[part] {
            judged
                .looser
                .push(format!("{part}: {} is not {}", seen[part], want[part]));
        }
    }
    if ours.is_null() {
        return judged;
    }
    for part in ["cwd", "env"] {
        if ours[part] != theirs[part] {
            judged.looser.push(format!(
                "spawn.{part}: {} is not {}",
                ours[part], theirs[part]
            ));
        }
    }
    // The sandbox program is started by its absolute path, where the TypeScript names it bare.
    let (cmd, bare) = (
        ours["cmd"].as_str().unwrap_or(""),
        theirs["cmd"].as_str().unwrap_or(""),
    );
    if cmd == format!("{PROGRAMS}/{bare}") && !bare.contains('/') {
        judged
            .stricter
            .insert("the sandbox program is started by its absolute path");
    } else if cmd != bare {
        judged
            .looser
            .push(format!("spawn.cmd: {cmd} is not {bare}"));
    }
    // More folders are read-only in the sandbox; everything the TypeScript mounts is there, in its order.
    let empty = Vec::new();
    let (args, their_args) = (
        ours["args"].as_array().unwrap_or(&empty),
        theirs["args"].as_array().unwrap_or(&empty),
    );
    if args != their_args {
        if without_added_mounts(args, their_args).as_ref() == Some(their_args) {
            judged
                .stricter
                .insert("the folders of omp, Bun and the scanner are read-only in the sandbox");
        } else {
            judged.looser.push(format!(
                "spawn.args: {} is not {}",
                ours["args"], theirs["args"]
            ));
        }
    }
    judged
}

/// What this program did in `mode`, judged against the golden file.
fn judged(mode: &str) -> Judged {
    let file = golden(mode);
    let (world, case) = case_in_world(&format!("run-{mode}"), &file);
    let seen = normalised(&launch(&case, &world), &case, &world);
    judge(&seen, &expected(&file))
}

/// The test of one mode: nothing differs but in a stricter kind.
fn compare(mode: &str) {
    let judged = judged(mode);
    assert!(judged.looser.is_empty(), "{mode}: {:#?}", judged.looser);
}

/// Over every mode: the count of differences in which this program is looser than the TypeScript launcher is 0.
/// The kinds in which it is stricter are fixed: a new one has to be named here.
#[test]
fn this_program_is_never_looser_than_the_typescript_launcher() {
    let mut looser = Vec::new();
    let mut stricter = BTreeSet::new();
    for mode in MODES {
        let judged = judged(mode);
        looser.extend(
            judged
                .looser
                .into_iter()
                .map(|what| format!("{mode}: {what}")),
        );
        stricter.extend(judged.stricter);
    }
    println!(
        "looser={} stricter={} kinds: {stricter:?}",
        looser.len(),
        stricter.len()
    );
    assert_eq!(looser.len(), 0, "{looser:#?}");
    assert_eq!(
        stricter.into_iter().collect::<Vec<_>>(),
        [
            "the folders of omp, Bun and the scanner are read-only in the sandbox",
            "the sandbox program is started by its absolute path",
        ]
    );
}

#[test]
fn a_difference_is_looser_unless_it_is_one_of_the_stricter_kinds() {
    let spawn =
        |cmd: &str, args: &[&str]| json!({ "cmd": cmd, "args": args, "cwd": "/s", "env": {} });
    let run = |spawn: Value| json!({ "calls": ["spawn"], "spawn": spawn, "stderr": [], "exit": 0 });
    let theirs = run(spawn(
        "bwrap",
        &["--bind", "/h", "/h", "--ro-bind", "/r", "/r", "--", "omp"],
    ));
    assert_eq!(judge(&theirs, &theirs).looser.len(), 0);
    // One more read-only folder and the absolute program: stricter.
    let more = [
        "--bind",
        "/h",
        "/h",
        "--bind",
        "/h/.bun",
        "/h/.bun",
        "--ro-bind",
        "/h/.bun/bin",
        "/h/.bun/bin",
        "--ro-bind",
        "/r",
        "/r",
        "--",
        "omp",
    ];
    let ours = judge(&run(spawn("/usr/bin/bwrap", &more)), &theirs);
    assert_eq!((ours.looser.len(), ours.stricter.len()), (0, 2), "{ours:?}");
    // A mount that is missing, another program, another argument, a start where they refuse: looser.
    let fewer = ["--bind", "/h", "/h", "--", "omp"];
    assert_eq!(judge(&run(spawn("bwrap", &fewer)), &theirs).looser.len(), 1);
    assert_eq!(
        judge(&run(spawn("/tmp/bwrap", &more[..0])), &theirs)
            .looser
            .len(),
        2
    );
    let other = [
        "--bind",
        "/h",
        "/h",
        "--ro-bind",
        "/r",
        "/r",
        "--",
        "omp",
        "-e",
        "x.ts",
    ];
    assert_eq!(judge(&run(spawn("bwrap", &other)), &theirs).looser.len(), 1);
    // A writable mount of a folder the TypeScript does not open, or of one with nothing read-only in it: looser.
    let opened = [
        "--bind",
        "/h",
        "/h",
        "--bind",
        "/etc",
        "/etc",
        "--ro-bind",
        "/r",
        "/r",
        "--",
        "omp",
    ];
    assert_eq!(
        judge(&run(spawn("bwrap", &opened)), &theirs).looser.len(),
        1
    );
    let idle = [
        "--bind",
        "/h",
        "/h",
        "--bind",
        "/h/x",
        "/h/x",
        "--ro-bind",
        "/r",
        "/r",
        "--",
        "omp",
    ];
    assert_eq!(judge(&run(spawn("bwrap", &idle)), &theirs).looser.len(), 1);
    // A read-only mount of a folder the TypeScript does not show: looser.
    let shown = [
        "--bind",
        "/h",
        "/h",
        "--ro-bind",
        "/elsewhere",
        "/elsewhere",
        "--ro-bind",
        "/r",
        "/r",
        "--",
        "omp",
    ];
    assert_eq!(judge(&run(spawn("bwrap", &shown)), &theirs).looser.len(), 1);
    let refused = json!({ "calls": [], "spawn": null, "stderr": [], "exit": 1 });
    assert_eq!(judge(&theirs, &refused).looser.len(), 1);
    let stricter = judge(&refused, &theirs);
    assert_eq!((stricter.looser.len(), stricter.stricter.len()), (0, 1));
}

/// One test per mode, and the list of them.
macro_rules! modes {
    ($($mode:ident),* $(,)?) => {
        const MODES: &[&str] = &[$(stringify!($mode)),*];
        $(
            #[test]
            fn $mode() {
                compare(stringify!($mode));
            }
        )*
    };
}

modes!(
    session_bare,
    session_prompt,
    session_word,
    session_old_word,
    session_resume,
    session_session_id,
    session_continue,
    session_attended,
    session_no_engine,
    session_attached_headless,
    session_attached_window,
    acp,
    acp_isolate,
    rpc,
    sandbox_bwrap_broken,
    refused_sandbox_broken,
    refused_sandbox_required_acp,
    refused_no_gate,
    refused_missing_part,
    refused_missing_part_acp,
    refused_missing_part_rpc,
    refused_missing_part_attached,
    refused_isolate_no_overlay,
    refused_missing_browser_approval,
    refused_missing_start_preload,
    refused_preflight_acp,
    refused_preflight_rpc,
    refused_project_env,
    child_exit_3,
    spawn_error,
    refused_foreign_extension,
    refused_missing_overlay,
    refused_preflight,
    refused_no_omp,
    refused_sandbox_required,
    sandbox_bwrap_proxy,
    sandbox_bwrap_network_off,
);

/// The git blob id of a file of this checkout.
fn blob_id(file: &str) -> String {
    let out = std::process::Command::new("git")
        .args(["-C", CHECKOUT, "hash-object", file])
        .output()
        .expect("git");
    assert!(out.status.success(), "git hash-object {file}");
    String::from_utf8(out.stdout)
        .expect("an id")
        .trim()
        .to_owned()
}

/// Every file was written by one run of the exporter, from the launcher as this checkout holds it, and the
/// files of `harness/omp` it names are there.
#[test]
fn every_mode_has_a_file_written_from_the_launcher_of_this_checkout() {
    let mut files: Vec<String> = std::fs::read_dir(RUN)
        .expect("run folder")
        .map(|f| f.expect("entry").file_name().into_string().expect("name"))
        .collect();
    files.sort();
    let mut modes: Vec<String> = MODES.iter().map(|m| format!("{m}.json")).collect();
    modes.sort();
    assert_eq!(files, modes, "the files of run/ and the modes tested here");
    let blobs = golden(MODES[0])["source"]["blobs"].clone();
    let recorded = string_map(&blobs);
    assert!(recorded.contains_key("harness/launcher/lucid_acp.ts"));
    for (file, id) in &recorded {
        assert_eq!(
            &blob_id(file),
            id,
            "{file} changed: run native/fixtures/lucid-cli/export_run.ts again"
        );
    }
    for mode in MODES {
        let file = golden(mode);
        assert_eq!(
            file["source"]["blobs"], blobs,
            "{mode}: the launcher's files"
        );
        assert_eq!(file["mode"], json!(mode), "{mode}: the mode in the file");
        let args = file["spawn"]["args"].as_array();
        for arg in args.into_iter().flatten().filter_map(Value::as_str) {
            if let Some(name) = arg.strip_prefix("<repo>/harness/omp/") {
                assert!(Path::new(OMP_FILES).join(name).exists(), "{mode}: {name}");
            }
        }
    }
}

/// What the golden file `file` records, as a run that did exactly that in `case`'s world.
fn recorded(file: &Value, case: &Case, world: &World) -> Observed {
    let filled = with_strings(file, &|text| world.expand(text));
    let spawn = (!filled["spawn"].is_null()).then(|| Spawned {
        cmd: filled["spawn"]["cmd"].as_str().expect("cmd").to_owned(),
        args: strings(&filled["spawn"]["args"]),
        cwd: filled["spawn"]["cwd"].as_str().expect("cwd").to_owned(),
        env: applied(&case.env, &filled["spawn"]["env"]),
    });
    let lines: Vec<String> = strings(&filled["stderr"])
        .iter()
        .map(|line| own_prefix(line))
        .collect();
    let mut stderr = lines.join("\n");
    if !lines.is_empty() {
        stderr.push('\n');
    }
    Observed {
        calls: strings(&filled["calls"]),
        spawn,
        stderr,
        exit: i32::try_from(filled["exit"].as_i64().expect("exit")).expect("an exit code"),
    }
}

/// The stubs of a case and what its file records belong together: a regenerated file in which a stub no longer
/// reaches its branch fails here.
fn check_stubs(case: &Case, world: &World, seen: &Observed) {
    let mode = &case.mode;
    let spawn = seen.spawn.as_ref();
    assert_eq!(case.cwd, world.ws, "{mode}: started in the workspace");
    if let Some(s) = spawn {
        assert_eq!(s.cwd, world.start, "{mode}: omp starts in the start folder");
        let code = case.stubs.child.unwrap_or(127);
        assert_eq!(seen.exit, code, "{mode}: the child's exit code");
    }
    if let Err(why) = &case.stubs.preflight {
        assert!(
            spawn.is_none(),
            "{mode}: nothing starts after a failed probe"
        );
        assert!(
            seen.stderr.contains(why),
            "{mode}: the probe's reason is printed"
        );
    }
    let cmd = spawn.map(|s| s.cmd.as_str());
    match case.stubs.sandbox {
        Sandbox::Bwrap => assert!(
            cmd.is_some_and(|c| c == "bwrap" || c.ends_with("/bwrap")),
            "{mode}: wrapped"
        ),
        Sandbox::Required | Sandbox::BrokenRequired => {
            assert_eq!((cmd, seen.exit), (None, 1), "{mode}: refused");
        }
        Sandbox::None | Sandbox::Broken => {
            assert!(cmd.is_none_or(|c| c == world.bun), "{mode}: not wrapped");
        }
    }
    let proxy = spawn.and_then(|s| s.env.get("HTTP_PROXY").cloned());
    let url = case
        .stubs
        .proxy
        .map(|port| format!("http://127.0.0.1:{port}"));
    assert_eq!(proxy, url, "{mode}: the proxy in the child's environment");
    let cut = spawn.is_some_and(|s| s.args.iter().any(|a| a == "--unshare-net"));
    let wrapped_without_proxy = case.stubs.sandbox == Sandbox::Bwrap && url.is_none();
    assert_eq!(
        cut, wrapped_without_proxy,
        "{mode}: the network is cut without a proxy"
    );
    let attached = seen.calls.iter().any(|c| c == "detach");
    assert_eq!(attached, case.stubs.engine.is_some(), "{mode}: attached");
    if let (Some(reply), Some(spawn)) = (&case.stubs.engine, spawn) {
        for (name, value) in string_map(&reply["env"]) {
            assert_eq!(
                spawn.env.get(&name),
                Some(&value),
                "{mode}: {name} from the engine"
            );
        }
    }
}

#[test]
fn golden_files_go_through_the_helpers_unchanged() {
    for name in MODES {
        let file = golden(name);
        let (world, case) = case_in_world(&format!("replay-{name}"), &file);
        let filled = with_strings(&file, &|text| world.expand(text));
        let back = with_strings(&filled, &|text| world.placeholders(text));
        assert_eq!(back, file, "{name}: paths filled in and taken out again");
        let kind = match *name {
            "acp"
            | "acp_isolate"
            | "refused_isolate_no_overlay"
            | "refused_missing_part_acp"
            | "refused_preflight_acp"
            | "refused_sandbox_required_acp" => Mode::Acp,
            "rpc" | "refused_missing_part_rpc" | "refused_preflight_rpc" => Mode::Rpc,
            _ => Mode::Session,
        };
        assert_eq!(mode(&case.argv), kind, "{name}: the mode of its argv");
        // What this program did holds what the stubs stand for, too.
        check_stubs(&case, &world, &launch(&case, &world));
        // A run that does what the file records normalises to what the file expects.
        let seen = recorded(&file, &case, &world);
        assert_eq!(normalised(&seen, &case, &world), expected(&file), "{name}");
        check_stubs(&case, &world, &seen);
    }
}
