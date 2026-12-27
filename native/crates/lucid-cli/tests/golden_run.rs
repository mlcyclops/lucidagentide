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
//! The run itself is not in this crate yet, so the test of each mode is ignored. The checks of the files and of
//! the helpers run now.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use lucid_cli::cli::{Delegated, Mode, mode};
use lucid_cli::repo::Env;
use serde_json::{Map, Value, json};

/// The golden files.
const RUN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/lucid-cli/run");
/// `harness/omp` of this checkout: the files the fixture repo holds.
const OMP_FILES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../harness/omp");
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
    /// A fresh world for `name`, without the files of the fixture repo that `absent` lists.
    fn new(name: &str, absent: &[String]) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("golden-run-{name}"));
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
        world.build(absent);
        world
    }

    /// The folders and files, as `export_run.ts` makes them. The start folder is the launcher's to make.
    fn build(&self, absent: &[String]) {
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
        for (file, text) in [(&cli, "#!/usr/bin/env bun\n"), (&self.bun, "")] {
            std::fs::write(file, text).expect("fixture file");
            std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755))
                .expect("executable");
        }
        symlink(
            "../@oh-my-pi/pi-coding-agent/dist/cli.js",
            format!("{bins}/omp"),
        )
        .expect("omp link");
        for file in absent {
            std::fs::remove_file(format!("{repo}/{file}")).expect("absent file");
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
    }
}

/// The world of the golden file `file` under the name `name`, and its case with the world's paths filled in.
fn case_in_world(name: &str, file: &Value) -> (World, Case) {
    let world = World::new(name, &stubs(file).absent);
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

/// A line of the TypeScript's stderr as this program writes it.
fn own_prefix(line: &str) -> String {
    let (theirs, own) = SESSION_PREFIX;
    match line.strip_prefix(theirs) {
        Some(rest) => format!("{own}{rest}"),
        None => line.to_owned(),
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

/// Runs `case` in `world` with this crate's launcher, its spawn, scanner probe, sandbox, proxy and engine replaced
/// as `case.stubs` says, and returns what it did.
///
/// The run (`src/run.rs`) is not in this crate yet. The change that adds it writes this body and takes the
/// `#[ignore]` off the tests of the modes.
fn launch(case: &Case, world: &World) -> Observed {
    unimplemented!(
        "{} in {}: this crate cannot run a session, `acp` or `--mode rpc` yet",
        case.mode,
        world.root
    )
}

/// The test of one mode.
fn compare(mode: &str) {
    let file = golden(mode);
    let (world, case) = case_in_world(&format!("run-{mode}"), &file);
    let seen = normalised(&launch(&case, &world), &case, &world);
    let want = expected(&file);
    // Never looser than the TypeScript: where it refuses, nothing starts here.
    assert!(
        !want["spawn"].is_null() || seen["spawn"].is_null(),
        "{mode}: omp was started where the TypeScript launcher refuses"
    );
    for part in ["exit", "stderr", "calls", "spawn"] {
        assert_eq!(seen[part], want[part], "{mode}: {part}");
    }
}

/// One test per mode, and the list of them.
macro_rules! modes {
    ($($mode:ident),* $(,)?) => {
        const MODES: &[&str] = &[$(stringify!($mode)),*];
        $(
            #[test]
            #[ignore = "needs slice F"]
            fn $mode() {
                compare(stringify!($mode));
            }
        )*
    };
}

modes!(
    session_bare,
    session_prompt,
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
    refused_foreign_extension,
    refused_missing_overlay,
    refused_preflight,
    refused_no_omp,
    refused_sandbox_required,
    sandbox_bwrap_proxy,
    sandbox_bwrap_network_off,
);

#[test]
fn every_mode_has_a_file_and_all_are_from_one_commit() {
    let mut files: Vec<String> = std::fs::read_dir(RUN)
        .expect("run folder")
        .map(|f| f.expect("entry").file_name().into_string().expect("name"))
        .collect();
    files.sort();
    let mut modes: Vec<String> = MODES.iter().map(|m| format!("{m}.json")).collect();
    modes.sort();
    assert_eq!(files, modes, "the files of run/ and the modes tested here");
    let sha = golden(MODES[0])["source"]["sha"].clone();
    let hex = sha.as_str().expect("sha");
    assert!(
        hex.len() == 40 && hex.bytes().all(|b| b.is_ascii_hexdigit()),
        "a commit: {hex}"
    );
    for mode in MODES {
        let file = golden(mode);
        assert_eq!(file["source"]["sha"], sha, "{mode}: the commit");
        assert_eq!(file["mode"], json!(mode), "{mode}: the mode in the file");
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
        assert_eq!(seen.exit, 0, "{mode}: the child's exit code");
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
        Sandbox::Bwrap => assert_eq!(cmd, Some("bwrap"), "{mode}: wrapped"),
        Sandbox::Required => assert_eq!((cmd, seen.exit), (None, 1), "{mode}: refused"),
        Sandbox::None => assert!(cmd.is_none_or(|c| c == world.bun), "{mode}: not wrapped"),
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
    if let Some(reply) = &case.stubs.engine {
        let env = &spawn.expect("an attached session starts omp").env;
        for (name, value) in string_map(&reply["env"]) {
            assert_eq!(
                env.get(&name),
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
            "acp" | "acp_isolate" => Delegated::Acp,
            "rpc" => Delegated::Rpc,
            _ => Delegated::Session,
        };
        assert_eq!(
            mode(&case.argv),
            Mode::Delegate(kind),
            "{name}: the mode of its argv"
        );
        // A run that does what the file records normalises to what the file expects.
        let seen = recorded(&file, &case, &world);
        assert_eq!(normalised(&seen, &case, &world), expected(&file), "{name}");
        check_stubs(&case, &world, &seen);
    }
}
