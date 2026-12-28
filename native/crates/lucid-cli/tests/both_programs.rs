// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The built `lucid` and `bun harness/launcher/lucid_acp.ts`, started with the same variables, byte for byte,
//! for the session, `acp` and `--mode rpc`: the same exit code, omp started by both or neither, contained
//! alike, and with the same arguments, working folder and environment (the proxy's port aside). No engine;
//! omp is `tests/fake_omp.sh` behind a script that first says which mount namespace it is in, and the
//! scanner's Python is `tests/fake_sidecar.sh`.
//!
//! This program may refuse or protect more than the TypeScript, only in the kinds of [`Stricter`].
//! Needs a Bun on PATH, a bubblewrap that works and the repo's `node_modules`. Without Bun or bubblewrap it
//! says why and passes, except with `CI` or `LUCID_BOTH_PROGRAMS` set, where it fails. Without the packages it
//! says so and passes, except with `LUCID_BOTH_PROGRAMS` set, as the step of CI that installs them does.
#![cfg(target_os = "linux")]

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use lucid_cli::sandbox::{Backend, ResolveOpts, locate_program, resolve_backend};

const FAKE_OMP: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_omp.sh");
const FAKE_SIDECAR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_sidecar.sh");
const CHECKOUT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");
/// Where the system's programs and its bubblewrap are.
const SYSTEM_PATH: &str = "/usr/bin:/bin";
const RUNS: [&[&str]; 3] = [&["-p", "hi"], &["acp"], &["--mode", "rpc"]];

/// The ways this program may refuse or protect more than the TypeScript launcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stricter {
    /// A `LUCID_OMP_ONLY` that is not an absolute path names no omp; the TypeScript takes it from the
    /// folder the user is in.
    RelativeOmpOnly,
}

/// One start: what differs from the plain one (`None`: the variable is not set).
struct Row {
    vars: Vec<(OsString, Option<OsString>)>,
    stricter: Option<Stricter>,
    /// Neither program starts omp, and these are their exit codes: this one's, then the TypeScript's.
    neither: Option<(i32, i32)>,
    /// A variable omp may get from the TypeScript alone: one whose name is not text, which this program leaves
    /// out, as Bun 1.4.4 does and Bun 1.5.0 does not.
    theirs_alone: Option<&'static str>,
}

fn set(name: &str, value: impl Into<OsString>) -> (OsString, Option<OsString>) {
    (name.into(), Some(value.into()))
}

fn unset(name: &str) -> (OsString, Option<OsString>) {
    (name.into(), None)
}

fn row(vars: impl IntoIterator<Item = (OsString, Option<OsString>)>) -> Row {
    Row {
        vars: vars.into_iter().collect(),
        stricter: None,
        neither: None,
        theirs_alone: None,
    }
}

/// `text` with a byte after it that is not UTF-8.
fn not_text(text: impl AsRef<OsStr>) -> OsString {
    let mut bytes = text.as_ref().as_bytes().to_vec();
    bytes.push(0xff);
    OsString::from_vec(bytes)
}

/// A home folder, a data folder, a project, a PATH without bubblewrap, the omp of the test's own, one that is
/// a Bun script, one that looks for a file, and a folder outside them with a `bun` of the test's own, a second
/// home folder that holds that omp too and, beside it, a folder whose name goes on with a backslash and one
/// with a name of its own.
struct World {
    root: PathBuf,
    /// Under `/tmp`, which a sandbox has one of its own of: it is seen inside only when it is mounted.
    outside: PathBuf,
}

impl World {
    fn new() -> Self {
        // In the checkout's target folder, not the temp folder: a sandbox gives the child a temp folder of
        // its own.
        let root =
            PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("both-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["home", "data", "project", "bare"] {
            std::fs::create_dir_all(root.join(dir)).expect("scratch folder");
        }
        let outside = PathBuf::from(format!("/tmp/lucid-both-bun-{}", std::process::id()));
        std::fs::create_dir_all(&outside).expect("folder");
        let world = Self {
            root: root.canonicalize().expect("scratch folder"),
            outside,
        };
        // Written before anything is started, so no start finds it open for writing.
        let omp = world.path("omp");
        let script = format!(
            "#!/bin/sh\nprintf 'ns=%s\\n' \"$(readlink /proc/self/ns/mnt)\"\nexec '{FAKE_OMP}' \"$@\"\n"
        );
        std::fs::write(&omp, script).expect("omp");
        std::fs::set_permissions(&omp, std::fs::Permissions::from_mode(0o755)).expect("executable");
        // The `bun` says that omp ran, as the other stand-in does.
        let bun_omp = world.path("bun-omp");
        std::fs::write(&bun_omp, "#!/usr/bin/env bun\n").expect("omp");
        let bun = world.outside.join("bun");
        std::fs::write(
            &bun,
            "#!/bin/sh\nprintf 'ns=%s\\n' \"$(readlink /proc/self/ns/mnt)\"\nexit 7\n",
        )
        .expect("bun");
        // The scanner's Python in the folder beside the second home folder, a file next to it, and an omp that
        // says whether it can read that file.
        let (home, beside) = (world.outside.join("h"), world.outside.join("h\\x"));
        for dir in [&home, &beside] {
            std::fs::create_dir_all(dir).expect("folder");
        }
        let python = beside.join("python");
        std::fs::copy(FAKE_SIDECAR, &python).expect("scanner");
        std::fs::write(beside.join("file"), "not for omp").expect("file");
        let looking = world.path("looking-omp");
        let script = format!(
            "#!/bin/sh\nprintf 'ns=%s\\n' \"$(readlink /proc/self/ns/mnt)\"\nif [ -r \"$BESIDE\" ]; then echo beside=read; else echo beside=absent; fi\nexec '{FAKE_OMP}' \"$@\"\n"
        );
        std::fs::write(&looking, &script).expect("omp");
        // In a folder of its own inside that home folder, which this program keeps read-only.
        let at_home = home.join("bin/omp");
        std::fs::create_dir_all(home.join("bin")).expect("folder");
        std::fs::write(&at_home, script).expect("omp");
        let sibling = world.outside.join("sibling");
        std::fs::create_dir_all(&sibling).expect("folder");
        std::fs::write(sibling.join("file"), "not for omp").expect("file");
        for file in [
            Path::new(&bun_omp),
            &bun,
            &python,
            Path::new(&looking),
            &at_home,
        ] {
            let mode = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(file, mode).expect("executable");
        }
        // `../omp` names the script from the project, which the TypeScript looks from, and from the start
        // folder, which it starts from.
        symlink(&omp, world.root.join("data/omp")).expect("link");
        for name in ["env", "sort", "readlink"] {
            let link = world.root.join("bare").join(name);
            symlink(format!("/usr/bin/{name}"), link).expect("link");
        }
        world
    }

    fn path(&self, name: &str) -> OsString {
        self.root.join(name).into_os_string()
    }

    /// A PATH with the folder of the test's `bun` before the system's.
    fn bun_path(&self) -> OsString {
        let mut path = self.outside.clone().into_os_string();
        path.push(":");
        path.push(SYSTEM_PATH);
        path
    }

    /// `program` with the variables of a plain start and nothing else of this machine, then those of `row`.
    fn start(&self, mut program: Command, args: &[&str], row: &Row) -> Did {
        program
            .args(args)
            .current_dir(self.root.join("project"))
            .env_clear()
            .env("PATH", SYSTEM_PATH)
            .env("HOME", self.path("home"))
            .env("LUCID_DATA_ROOT", self.path("data"))
            .env("LUCID_OMP_ONLY", self.path("omp"))
            // What is started without LUCID_OMP_ONLY, ahead of any omp of this machine.
            .env("LUCID_OMP_BIN", self.path("omp"))
            .env("LUCID_WORKSPACE", self.path("project"))
            .env("LUCID_PERMITTED_MODELS", "a/b")
            .env("SCANNER_PYTHON", FAKE_SIDECAR)
            .env("SCANNER_FAKE", "ok")
            .env("LUCID_TUI_ENGINE", "0")
            .env("FAKE_OMP_EXIT", "7");
        for (name, value) in &row.vars {
            match value {
                Some(value) => program.env(name, value),
                None => program.env_remove(name),
            };
        }
        Did::of(&program.output().expect("start"))
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
        let _ = std::fs::remove_dir_all(&self.outside);
    }
}

/// What one of the two programs did with a start.
struct Did {
    code: Option<i32>,
    /// What omp printed (arguments, working folder, environment), one line each. `None`: it did not run.
    omp: Option<Vec<String>>,
    contained: bool,
    stderr: String,
}

impl Did {
    fn of(out: &std::process::Output) -> Self {
        let ours = std::fs::read_link("/proc/self/ns/mnt").expect("mount namespace");
        let mut lines = out.stdout.split(|b| *b == b'\n');
        let ns = lines.next().and_then(|l| l.strip_prefix(b"ns="));
        Self {
            code: out.status.code(),
            contained: ns.is_some_and(|ns| ns != ours.as_os_str().as_bytes()),
            omp: ns.map(|_| lines.map(line).collect()),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }
}

/// A line as text that keeps every byte, with the proxy's port out: each start has a proxy of its own.
fn line(bytes: &[u8]) -> String {
    let text = bytes.escape_ascii().to_string();
    match text.split_once("127.0.0.1:") {
        Some((head, port)) => {
            let rest = port.trim_start_matches(|c: char| c.is_ascii_digit());
            format!("{head}127.0.0.1:PORT{rest}")
        }
        None => text,
    }
}

/// Why `ours` may not stand beside `theirs`, if it may not.
fn judge(ours: &Did, theirs: &Did, row: &Row) -> Option<String> {
    if let Some((our_code, their_code)) = row.neither {
        let held = ours.omp.is_none()
            && theirs.omp.is_none()
            && ours.code == Some(our_code)
            && theirs.code == Some(their_code);
        return (!held).then(|| {
            format!(
                "omp ran {} and {}, exit codes {:?} and {:?}: {}{}",
                ours.omp.is_some(),
                theirs.omp.is_some(),
                ours.code,
                theirs.code,
                ours.stderr,
                theirs.stderr
            )
        });
    }
    let stricter = row.stricter;
    if ours.omp.is_some() && theirs.omp.is_none() {
        return Some("LOOSER: lucid starts omp where the TypeScript refuses".to_owned());
    }
    if ours.omp.is_some() && theirs.contained && !ours.contained {
        return Some("LOOSER: lucid's omp is not contained and the TypeScript's is".to_owned());
    }
    let refused_more = ours.omp.is_none() && theirs.omp.is_some();
    let contained_more = ours.contained && !theirs.contained && theirs.omp.is_some();
    if refused_more || contained_more {
        return match stricter {
            Some(_) => None,
            None => Some(format!("stricter in a kind not listed: {}", ours.stderr)),
        };
    }
    if let Some(kind) = stricter {
        return Some(format!("listed as {kind:?} and lucid is not stricter"));
    }
    if ours.code != theirs.code {
        return Some(format!("exit code {:?}, not {:?}", ours.code, theirs.code));
    }
    let ours = ours.omp.as_deref()?;
    let mut theirs = theirs.omp.clone()?;
    theirs.retain(|l| !row.theirs_alone.is_some_and(|name| l.starts_with(name)));
    let theirs = theirs.as_slice();
    let only = |a: &[String], b: &[String]| -> Vec<String> {
        a.iter().filter(|l| !b.contains(l)).cloned().collect()
    };
    (ours != theirs).then(|| {
        format!(
            "omp was started differently: only lucid {:?}, only the TypeScript {:?}",
            only(ours, theirs),
            only(theirs, ours)
        )
    })
}

fn rows(world: &World) -> Vec<Row> {
    let (omp, project) = (world.path("omp"), world.path("project"));
    // A folder whose own name is not text: there, but not under the name Bun reads.
    let odd = not_text(&project);
    std::fs::create_dir_all(&odd).expect("folder");
    let odd_path = not_text("/nope");
    let mut odd_path_list = odd_path.into_vec();
    odd_path_list.extend_from_slice(format!(":{SYSTEM_PATH}").as_bytes());
    let names = [
        "LUCID_OMP_ONLY",
        "LUCID_WORKSPACE",
        "PATH",
        "LUCID_PERMITTED_MODELS",
    ];
    let mut rows = vec![
        row([]),
        row([set("LUCID_OMP_ONLY", not_text(&omp))]),
        row([set("LUCID_WORKSPACE", odd)]),
        row([set("LUCID_WORKSPACE", not_text("/nope"))]),
        row([set("PATH", OsString::from_vec(odd_path_list))]),
        row([set("LUCID_PERMITTED_MODELS", not_text("a/b"))]),
    ];
    rows.extend(names.map(|name| row([unset(name)])));
    rows.push(row(names.map(unset)));
    rows.extend(names.map(|name| row([set(name, "")])));
    rows.extend([
        row([set("PATH", world.path("bare"))]),
        // Relative, from the folder the user is in: the sandbox gets the absolute folder. The empty one is
        // among the empty values above.
        row([set("LUCID_WORKSPACE", "../data")]),
        // Variables a start reads or must not pass on, inherited from whoever started it.
        row([
            // Not a preload of a missing file: that stops the Bun that runs the TypeScript.
            set("BUN_OPTIONS", "--smol"),
            set("LUCID_WEB_UNATTENDED", "0"),
            set("LUCID_BROWSER_URL", "http://127.0.0.1:1/x"),
            set("LUCID_LANE_CHANNEL", "lane"),
            set("HTTP_PROXY", "http://proxy.invalid:3128"),
            set("HTTPS_PROXY", "http://proxy.invalid:3128"),
            set("NO_PROXY", "invalid"),
            set("LUCID_ATTENDED", "1"),
            set("LUCID_WELCOME", " OFF "),
            set("LUCID_CLI_RAW", not_text("not ")),
        ]),
        Row {
            theirs_alone: Some("LUCID_CLI_NAME_"),
            ..row([(not_text("LUCID_CLI_NAME_"), Some("x".into()))])
        },
        Row {
            // Without a sandbox: inside one the TypeScript does not find a relative program.
            vars: vec![
                set("LUCID_OMP_ONLY", "../omp"),
                set("PATH", world.path("bare")),
            ],
            stricter: Some(Stricter::RelativeOmpOnly),
            neither: None,
            theirs_alone: None,
        },
        // A folder beside the home folder whose name goes on with a backslash is not inside it.
        row([
            set("HOME", world.outside.join("h")),
            set("SCANNER_PYTHON", world.outside.join("h\\x/python")),
            set("BESIDE", world.outside.join("h\\x/file")),
            set("LUCID_OMP_ONLY", world.path("looking-omp")),
        ]),
        // omp in a home folder under `/tmp`: of the host's `/tmp` the sandbox shows that folder and no more.
        row([
            set("HOME", world.outside.join("h")),
            set("LUCID_OMP_ONLY", world.outside.join("h/bin/omp")),
            set("BESIDE", world.outside.join("sibling/file")),
        ]),
        Row {
            // omp is a Bun script and LUCID_BUN_BIN names no file, in a folder that has a `bun`. This
            // program says so; the TypeScript finds no `bun` inside its sandbox.
            neither: Some((1, 127)),
            ..row([
                set("LUCID_OMP_ONLY", world.path("bun-omp")),
                set("LUCID_BUN_BIN", world.outside.join("nope")),
                set("PATH", world.bun_path()),
            ])
        },
    ]);
    rows
}

/// Set where the two programs have to be compared: nothing missing is then a reason to pass.
const REQUIRED: &str = "LUCID_BOTH_PROGRAMS";

/// The Bun of PATH, or why this machine cannot compare the two.
fn bun_here() -> Result<PathBuf, String> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let bun = std::env::split_paths(&path)
        .map(|dir| dir.join("bun"))
        .find(|bun| bun.is_absolute() && bun.exists())
        .ok_or("no Bun on PATH")?;
    let resolution = resolve_backend(&ResolveOpts {
        platform: "linux",
        require_isolation: false,
        // Nothing is trusted without an absolute home folder and workspace.
        locate: &|bin| locate_program(bin, OsStr::new(SYSTEM_PATH), CHECKOUT, CHECKOUT, "linux"),
        probe: None,
        inner_program: None,
    });
    match resolution {
        Ok(r) if matches!(r.backend, Backend::Bwrap(_)) => Ok(bun),
        other => Err(format!(
            "no bubblewrap that can build a sandbox ({other:?})"
        )),
    }
}

#[test]
fn lucid_starts_omp_as_the_typescript_launcher_does() {
    let required = std::env::var_os(REQUIRED).is_some();
    let bun = match bun_here() {
        Ok(bun) => bun,
        Err(why) => {
            assert!(
                !required && std::env::var_os("CI").is_none(),
                "the two programs were not compared on a CI machine: {why}"
            );
            println!("skipped: {why}");
            return;
        }
    };
    if !Path::new(CHECKOUT).join("node_modules").is_dir() {
        assert!(
            !required,
            "the two programs were not compared: no {CHECKOUT}/node_modules"
        );
        println!("skipped: no {CHECKOUT}/node_modules");
        return;
    }
    let world = World::new();
    let rows = rows(&world);
    let entry = format!("{CHECKOUT}/harness/launcher/lucid_acp.ts");
    let compare = |args: &[&str]| -> Vec<String> {
        let mut wrong = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            let ours = world.start(Command::new(env!("CARGO_BIN_EXE_lucid")), args, row);
            let mut typescript = Command::new(&bun);
            typescript.arg(&entry);
            let theirs = world.start(typescript, args, row);
            // Two refusals would compare equal: the plain start must really start, inside the sandbox.
            if i == 0 {
                assert!(
                    theirs.contained && theirs.code == Some(7),
                    "{args:?}: {}",
                    theirs.stderr
                );
            }
            if let Some(why) = judge(&ours, &theirs, row) {
                wrong.push(format!("{args:?} {:?}: {why}", row.vars));
            }
        }
        wrong
    };
    let wrong: Vec<String> = std::thread::scope(|scope| {
        let runs = RUNS.map(|args| scope.spawn(move || compare(args)));
        runs.into_iter()
            .flat_map(|run| run.join().expect("run"))
            .collect()
    });
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
