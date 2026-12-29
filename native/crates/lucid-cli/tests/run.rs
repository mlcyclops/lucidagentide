// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The built `lucid` starting omp, run as a user runs it. omp is `tests/fake_omp.sh`, which prints what it
//! was started with, and the scanner's Python is `tests/fake_sidecar.sh`. The sandbox is the machine's: with
//! a working bubblewrap omp runs inside it, without one it runs as it is, and the cases hold either way.
//! The two cases that run the web gate on Bun need a Bun and the repo's `node_modules`; without them they say
//! why and pass, except with `LUCID_BOTH_PROGRAMS` set, where they fail.
#![cfg(unix)]

use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use lucid_models::engine_discovery::{
    EngineDiscovery, EngineNonceRecord, discovery_dir, discovery_path, engine_files_dir,
    prepare_discovery_dir, write_discovery,
};
use rustix::process::{Pid, Signal, kill_process};

const FAKE_OMP: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_omp.sh");
const FAKE_SIDECAR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_sidecar.sh");

/// A home folder, a data folder and a project of the test's own.
struct World {
    root: PathBuf,
}

impl World {
    fn new(name: &str) -> Self {
        // In the checkout's target folder, not the temp folder: a sandbox gives the child a temp folder of
        // its own.
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("run-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["home", "data", "project"] {
            std::fs::create_dir_all(root.join(dir)).expect("scratch folder");
        }
        Self {
            root: root.canonicalize().expect("scratch folder"),
        }
    }

    fn dir(&self, name: &str) -> String {
        self.root.join(name).to_string_lossy().into_owned()
    }

    /// `lucid` with a scanner that answers, the fake omp, no engine and nothing else of this machine.
    fn lucid(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_lucid"));
        cmd.env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.dir("home"))
            .env("LUCID_DATA_ROOT", self.dir("data"))
            .env("LUCID_OMP_ONLY", FAKE_OMP)
            .env("SCANNER_PYTHON", FAKE_SIDECAR)
            .env("SCANNER_FAKE", "ok")
            .env("LUCID_TUI_ENGINE", "0")
            .current_dir(self.root.join("project"));
        cmd
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The checkout this test was built in, which a dev build of `lucid` takes for its repo.
fn repo() -> String {
    let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.."));
    let root = root.canonicalize().expect("repo root");
    root.to_string_lossy().into_owned()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// What the fake omp printed: its arguments, its working folder and its environment.
struct Seen {
    args: Vec<String>,
    cwd: String,
    env: Vec<(String, String)>,
}

impl Seen {
    fn of(out: &Output) -> Self {
        let stdout = text(&out.stdout);
        let (args, rest) = stdout
            .rsplit_once("\ncwd=")
            .unwrap_or_else(|| panic!("omp did not run: {stdout}\n{}", text(&out.stderr)));
        let args = args
            .strip_prefix("arg=")
            .map(|a| a.split("\narg=").map(str::to_owned).collect())
            .unwrap_or_default();
        let (cwd, env) = rest.split_once('\n').expect("the environment");
        let env = env
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        Self {
            args,
            cwd: cwd.to_owned(),
            env,
        }
    }

    fn var(&self, name: &str) -> Option<&str> {
        let found = self.env.iter().find(|(k, _)| k == name);
        found.map(|(_, v)| v.as_str())
    }

    fn last(&self, n: usize) -> Vec<&str> {
        self.args[self.args.len() - n..]
            .iter()
            .map(String::as_str)
            .collect()
    }
}

/// The lines on stderr that are not about this machine's sandbox.
fn own_lines(out: &Output) -> Vec<String> {
    text(&out.stderr)
        .lines()
        .filter(|l| !l.contains("[sandbox] exec is NOT runtime-isolated"))
        .filter(|l| !l.contains("mediated egress proxy unavailable"))
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_session_starts_omp_in_the_start_folder_with_the_gate_first_and_the_users_arguments_last() {
    let world = World::new("session");
    let (repo, project) = (repo(), world.dir("project"));
    // The bytes the TypeScript launcher wrote for `lucid tui`, as the exporter recorded them.
    let golden: serde_json::Value = serde_json::from_str(include_str!(
        "../../../fixtures/lucid-cli/run/session_old_word.json"
    ))
    .expect("golden file");
    let notice = golden["stderr"][0].as_str().expect("the notice");
    let mut bare_args = None;
    for word in [&[][..], &["session"], &["tui"]] {
        let out = world
            .lucid()
            .args(word)
            .args(["--model", "haiku", "-p", "two words"])
            .env("BUN_OPTIONS", "--preload ./x.ts")
            .env("LUCID_CLI_RAW", OsStr::from_bytes(b"not \xff text"))
            .output()
            .expect("run lucid");
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        let said = if word == ["tui"] { &[notice][..] } else { &[] };
        assert_eq!(own_lines(&out), said);
        if word == ["tui"] {
            let line = format!("{notice}\n");
            assert!(out.stderr.starts_with(line.as_bytes()), "before the start");
        }
        let seen = Seen::of(&out);
        assert_eq!(&seen.args, bare_args.get_or_insert(seen.args.clone()));
        assert_eq!(
            seen.args[..4],
            [
                "--cwd".to_owned(),
                project.clone(),
                "--trusted-extension".to_owned(),
                format!("{repo}/harness/omp/security_extension.ts")
            ]
        );
        assert_eq!(seen.last(4), ["--model", "haiku", "-p", "two words"]);
        assert_eq!(seen.cwd, format!("{}/omp-start", world.dir("data")));
        assert_eq!(seen.var("LUCID_WEB_UNATTENDED"), Some("1"));
        assert_eq!(
            seen.var("LUCID_SCANNER_DIR"),
            Some(format!("{repo}/scanner-sidecar").as_str())
        );
        assert_eq!(seen.var("SCANNER_PYTHON"), Some(FAKE_SIDECAR));
        assert_eq!(seen.var("BUN_OPTIONS"), None, "not passed on to omp");
        // One that is not text is kept, with U+FFFD for the bad byte, as Bun reads it.
        assert_eq!(seen.var("LUCID_CLI_RAW"), Some("not \u{fffd} text"));
    }
}

#[test]
fn acp_and_rpc_start_omp_in_their_mode_and_return_its_exit_code() {
    let world = World::new("acp-rpc");
    let out = world
        .lucid()
        .args(["acp", "--isolate"])
        .env("FAKE_OMP_EXIT", "42")
        .output()
        .expect("run lucid");
    assert_eq!(out.status.code(), Some(42), "{}", text(&out.stderr));
    let seen = Seen::of(&out);
    assert_eq!(seen.args[..3], ["acp", "--cwd", &world.dir("project")]);
    let overlay = format!("{}/harness/omp/acp_config.yml", repo());
    let at = seen.args.iter().position(|a| a == "--isolate");
    assert_eq!(
        at.map(|i| seen.args[i + 1].as_str()),
        Some(overlay.as_str())
    );
    assert_eq!(seen.var("LUCID_WEB_UNATTENDED"), None);

    let out = world
        .lucid()
        .args(["--mode", "rpc", "--resume", "s1"])
        .env("LUCID_WORKSPACE", "/elsewhere")
        .output()
        .expect("run lucid");
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let seen = Seen::of(&out);
    // The panel's session works where it is started, whatever the workspace variable says.
    assert_eq!(seen.args[..2], ["--cwd", &world.dir("project")]);
    assert_eq!(seen.last(4), ["--mode", "rpc", "--resume", "s1"]);
}

#[test]
fn a_scanner_that_fails_refuses_every_run_with_exit_1_and_check_says_why() {
    let world = World::new("dead-scanner");
    let why = "scanner sidecar unreachable: scanner sidecar unavailable: exited code=3 signal=null";
    let gate = "the Lucid security gate must be loaded (never an ungated agent).";
    for (args, label, joint) in [
        (&["-p", "hi"][..], "lucid", " \u{2014}"),
        (&["acp"], "lucid acp", " \u{2014}"),
        (&["--mode", "rpc"], "lucid rpc", ":"),
    ] {
        let out = world
            .lucid()
            .args(args)
            .env("SCANNER_FAKE", "exit3")
            .output()
            .expect("run lucid");
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(text(&out.stdout), "", "omp was not started");
        assert_eq!(
            text(&out.stderr),
            format!("[{label}] FAIL-CLOSED: {why}\n[{label}] refusing to start{joint} {gate}\n")
        );
    }
    let check = |mode: &str| {
        let out = world
            .lucid()
            .arg("check")
            .env("SCANNER_FAKE", mode)
            .output();
        let out = out.expect("run lucid");
        (out.status.code(), text(&out.stdout), text(&out.stderr))
    };
    assert_eq!(
        check("exit3"),
        (
            Some(1),
            format!("[lucid check] FAIL-CLOSED: {why}\n"),
            String::new()
        )
    );
    assert_eq!(
        check("ok"),
        (
            Some(0),
            "[lucid check] OK: gate + scanner ready\n".to_owned(),
            String::new()
        )
    );
}

#[test]
fn the_refusals_that_need_no_scanner_failure_exit_1_2_and_127() {
    let world = World::new("refusals");
    let run = |cmd: &mut Command| {
        let out = cmd.output().expect("run lucid");
        (out.status.code(), text(&out.stdout), own_lines(&out))
    };
    // No omp: exit 1.
    let no_omp = run(world
        .lucid()
        .env("LUCID_OMP_ONLY", "/nonexistent/lucid-cli/omp"));
    assert_eq!(
        no_omp,
        (
            Some(1),
            String::new(),
            vec!["[lucid] omp is not installed (LUCID looked at LUCID_OMP_BIN, the bundled copy, ~/.bun/bin and the folders on PATH). Install it with: bun add -g @oh-my-pi/pi-coding-agent".to_owned()]
        )
    );
    // An extension of the user's: exit 2.
    let foreign = run(world.lucid().args(["--hook=/mine.ts", "-p", "hi"]));
    assert_eq!(
        foreign,
        (
            Some(2),
            String::new(),
            vec!["[lucid] LUCID loads only its own extensions, so it does not take --hook. In omp itself the option works as before.".to_owned()]
        )
    );
    // An omp that cannot be run: exit 127 with this program's line. Inside a sandbox it is the sandbox
    // program that cannot run it, and says so with its own exit code, which is handed on: 1 from bwrap,
    // 71 from sandbox-exec.
    let unusable = world.root.join("omp-not-a-program");
    std::fs::write(&unusable, "").expect("file");
    let (code, stdout, lines) = run(world.lucid().env("LUCID_OMP_ONLY", &unusable));
    assert_eq!(stdout, "");
    let line = lines.last().expect("a line");
    if line.starts_with("bwrap: ") {
        assert_eq!(code, Some(1), "{lines:?}");
    } else if line.starts_with("sandbox-exec: ") {
        assert_eq!(code, Some(71), "{lines:?}");
    } else {
        assert_eq!(code, Some(127), "{lines:?}");
        assert!(
            line.starts_with("[lucid] failed to launch omp: "),
            "{lines:?}"
        );
    }
}

#[test]
fn a_home_folder_that_is_not_absolute_refuses_the_runs_check_and_job() {
    let world = World::new("relative-home");
    let why = "the home folder (home) must be an absolute path";
    for (args, line) in [
        (&[][..], format!("[lucid] FAIL-CLOSED: {why}")),
        (&["acp"], format!("[lucid acp] FAIL-CLOSED: {why}")),
        (&["check"], format!("[lucid check] FAIL-CLOSED: {why}")),
        (&["job", "wake", "j1"], format!("lucid: {why}.")),
    ] {
        let out = world.lucid().args(args).env("HOME", "home").output();
        let out = out.expect("run lucid");
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        let said = format!("{}{}", text(&out.stdout), text(&out.stderr));
        assert_eq!(said, format!("{line}\n"), "{args:?}");
    }
}

/// The proxy runs in `lucid` and keeps its `resolv.conf` in a folder of the temp folder until it is stopped.
/// It is started only for a sandbox that contains, so this needs a working bubblewrap.
#[cfg(target_os = "linux")]
#[test]
fn the_egress_proxy_is_stopped_before_lucid_exits_after_omp_ends_and_after_a_refusal() {
    let bwrap = Command::new("/usr/bin/bwrap")
        .args(["--ro-bind", "/", "/", "/usr/bin/true"])
        .status();
    if !bwrap.is_ok_and(|s| s.success()) {
        assert!(
            std::env::var_os("CI").is_none(),
            "no working /usr/bin/bwrap on a CI machine"
        );
        eprintln!("skipped: no working /usr/bin/bwrap");
        return;
    }
    let world = World::new("proxy-stop");
    let tmp = world.root.join("tmp");
    std::fs::create_dir_all(&tmp).expect("scratch folder");
    let left = || {
        std::fs::read_dir(&tmp)
            .expect("temp folder")
            .map(|f| f.expect("entry").file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("lucid-egress-"))
            .count()
    };

    let mut child = world
        .lucid()
        .env("TMPDIR", &tmp)
        .env("FAKE_OMP_WAIT", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("run lucid");
    let mut line = String::new();
    BufReader::new(child.stdout.take().expect("stdout"))
        .read_line(&mut line)
        .expect("read");
    assert_eq!(line, "ready\n");
    assert_eq!(left(), 1, "the proxy runs while omp does");
    let pid = Pid::from_raw(i32::try_from(child.id()).expect("pid")).expect("pid");
    kill_process(pid, Signal::TERM).expect("signal");
    child.wait().expect("lucid ends");
    assert_eq!(left(), 0);

    // The start folder cannot be made: a refusal that comes after the proxy was started.
    let file = world.root.join("not-a-folder");
    std::fs::write(&file, "").expect("file");
    let mut refused = world.lucid();
    refused.env("TMPDIR", &tmp).env("LUCID_DATA_ROOT", &file);
    let out = refused.output().expect("run lucid");
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "", "nothing was started");
    let lines = own_lines(&out);
    assert!(
        lines.last().is_some_and(|l| l.starts_with("[lucid] ")),
        "{lines:?}"
    );
    assert!(!text(&out.stderr).contains("egress proxy unavailable"));
    assert_eq!(left(), 0);
}

#[test]
fn attended_takes_the_flag_away_and_tells_omp_a_person_is_there() {
    let world = World::new("attended");
    let out = world
        .lucid()
        .args(["--attended", "--no-engine", "-p", "x", "--", "--attended"])
        .env_remove("LUCID_TUI_ENGINE")
        .output()
        .expect("run lucid");
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(own_lines(&out), Vec::<String>::new(), "no engine was asked");
    let seen = Seen::of(&out);
    assert_eq!(seen.last(4), ["-p", "x", "--", "--attended"]);
    assert!(!seen.args.contains(&"--no-engine".to_owned()));
    assert_eq!(seen.var("LUCID_WEB_UNATTENDED"), Some("0"));
}

// ---- harness/launcher/tui_unattended.test.ts: the web gate inside omp, with the environment this program
// hands omp. The gate is TypeScript, so these cases need a Bun and the checkout's packages. ----

const BOUND_MS: u64 = 3_000;

/// What the gate answered: `null` (through), `"waited"` or a block with its reason; and how often it asked.
struct GateRun {
    result: serde_json::Value,
    asked: u64,
}

impl GateRun {
    fn reason(&self) -> &str {
        self.result["reason"].as_str().unwrap_or("")
    }
}

/// Fails where the web gate has to run and cannot, for the reason `why`.
fn may_not_skip(why: &str) {
    assert!(std::env::var_os("LUCID_BOTH_PROGRAMS").is_none(), "{why}");
}

/// A home folder with the user's lists, the gate runner, and the Bun that runs it.
struct Gate {
    world: World,
    bun: String,
}

impl Gate {
    /// `Err` says why this machine cannot run the gate.
    fn new(name: &str) -> Result<Self, String> {
        let path = std::env::var("PATH").unwrap_or_default();
        let bun = path
            .split(':')
            .map(|dir| format!("{dir}/bun"))
            .find(|bun| bun.starts_with('/') && std::path::Path::new(bun).exists());
        let packages = format!("{}/node_modules", repo());
        let Some(bun) = bun.filter(|_| std::path::Path::new(&packages).exists()) else {
            let why = format!("the web gate needs a Bun on PATH and {packages}");
            may_not_skip(&why);
            return Err(why);
        };
        let world = World::new(name);
        let omp = world.root.join("home").join(".omp");
        std::fs::create_dir_all(&omp).expect("folder");
        std::fs::write(
            omp.join("lucid-egress.json"),
            r#"{"allowHosts":["allowed.example"]}"#,
        )
        .expect("egress file");
        // Allowing everything is the default; these cases are about the hosts that leaves to a person.
        std::fs::write(
            omp.join("lucid-whitelist.json"),
            r#"{"posture":{"allowAll":false,"allowWebSearch":false}}"#,
        )
        .expect("whitelist file");
        let gate = format!("{}/harness/omp/web_read_gate.ts", repo());
        let runner = format!(
            r#"
import {{ webReadGate }} from {gate:?};
const [url, answer] = process.argv.slice(2);
let asked = 0;
const ctx = {{ hasUI: true, ui: {{ confirm: () => {{ asked++; return answer === "never" ? new Promise<boolean>(() => {{}}) : Promise.resolve(true); }} }} }};
const late = new Promise<"waited">((r) => setTimeout(() => r("waited"), {BOUND_MS}));
const result = await Promise.race([webReadGate("find", {{ path: url }}, ctx, process.env), late]);
console.log(JSON.stringify({{ result: result ?? null, asked }}));
process.exit(0);
"#
        );
        std::fs::write(world.root.join("gate_runner.ts"), runner).expect("runner");
        Ok(Self { world, bun })
    }

    /// The `LUCID_*` variables `lucid` hands omp for `args` and `env`.
    fn launch(&self, env: &[(&str, &str)], args: &[&str]) -> (Vec<(String, String)>, Seen) {
        let out = self
            .world
            .lucid()
            .args(args)
            .envs(env.iter().copied())
            .output()
            .expect("run lucid");
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        let seen = Seen::of(&out);
        let own = seen.env.iter().filter(|(k, _)| k.starts_with("LUCID_"));
        (own.cloned().collect(), seen)
    }

    /// The gate's answer for `url` in a process with `env`; the dialog answers yes or never.
    fn ask(&self, url: &str, env: &[(String, String)], answer: &str) -> GateRun {
        let out = Command::new(&self.bun)
            .arg(self.world.root.join("gate_runner.ts"))
            .args([url, answer])
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .env("HOME", self.world.dir("home"))
            .env("LUCID_AUDIT_PATH", self.world.dir("audit.jsonl"))
            .current_dir(repo())
            .output()
            .expect("run the gate");
        let stdout = text(&out.stdout);
        let line = stdout.trim().lines().last().unwrap_or("");
        let v: serde_json::Value = serde_json::from_str(line)
            .unwrap_or_else(|_| panic!("the gate runner failed: {}", text(&out.stderr)));
        GateRun {
            asked: v["asked"].as_u64().expect("asked"),
            result: v["result"].clone(),
        }
    }
}

#[test]
fn unattended_by_default_a_host_nobody_allowed_is_refused_at_once_and_audited() {
    let gate = match Gate::new("unattended") {
        Ok(gate) => gate,
        Err(why) => {
            println!("skipped: {why}");
            return;
        }
    };
    let (env, _) = gate.launch(&[], &[]);
    let refused = gate.ask("https://blocked.example/page", &env, "never");
    assert_eq!(refused.result["block"], true, "{}", refused.result);
    assert_eq!(refused.asked, 0, "nobody was asked");
    assert!(refused.reason().contains("blocked.example"));
    let how = ["allowHosts", "lucid-egress.json", "lucid-whitelist.json"];
    assert!(
        how.iter().any(|w| refused.reason().contains(w)),
        "{}",
        refused.reason()
    );
    // The refusal is in the audit file, with the host.
    let audit = std::fs::read_to_string(gate.world.dir("audit.jsonl")).unwrap_or_default();
    assert!(audit.contains("blocked.example"), "{audit}");
    // A host the user allowed passes, unattended, without a question.
    let allowed = gate.ask("https://allowed.example/x", &env, "never");
    assert!(allowed.result.is_null(), "{}", allowed.result);
    assert_eq!(allowed.asked, 0);
}

#[test]
fn attended_the_gate_asks_the_person_again() {
    let gate = match Gate::new("attended-gate") {
        Ok(gate) => gate,
        Err(why) => {
            println!("skipped: {why}");
            return;
        }
    };
    // By the variable: the person's yes lets the call through.
    let (env, _) = gate.launch(&[("LUCID_ATTENDED", "1")], &[]);
    let asked = gate.ask("https://ask.example/x", &env, "yes");
    assert!(asked.result.is_null(), "{}", asked.result);
    assert_eq!(asked.asked, 1);
    // Nobody answers: the gate waits, it does not refuse.
    let waits = gate.ask("https://ask.example/z", &env, "never");
    assert_eq!(waits.result, "waited");
    assert_eq!(waits.asked, 1);
    // By the flag, which omp never sees.
    let (env, seen) = gate.launch(&[], &["--attended", "-p", "hi"]);
    assert!(!seen.args.contains(&"--attended".to_owned()));
    assert_eq!(seen.last(2), ["-p", "hi"]);
    let asked = gate.ask("https://ask.example/y", &env, "yes");
    assert!(asked.result.is_null(), "{}", asked.result);
    assert_eq!(asked.asked, 1);
    // An omp without this program's variables, the desktop chat's, still asks.
    let desktop = gate.ask("https://gui.example/x", &[], "yes");
    assert!(desktop.result.is_null(), "{}", desktop.result);
    assert_eq!(desktop.asked, 1);
}

#[test]
fn sigterm_and_sighup_are_passed_on_to_omp() {
    let world = World::new("signals");
    for (signal, exit) in [(Signal::TERM, 42), (Signal::HUP, 43)] {
        let mut child = world
            .lucid()
            .env("FAKE_OMP_WAIT", "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("run lucid");
        let mut line = String::new();
        BufReader::new(child.stdout.take().expect("stdout"))
            .read_line(&mut line)
            .expect("read");
        assert_eq!(line, "ready\n", "omp waits with its traps set");
        let pid = Pid::from_raw(i32::try_from(child.id()).expect("pid")).expect("pid");
        kill_process(pid, signal).expect("signal lucid");
        let status = child.wait().expect("wait");
        // The signal reached what was started: omp, which exits with its own code, or the sandbox program
        // around it, which the signal ends (128 plus the signal). Never this program alone, which would
        // have no exit code.
        let ended = 128 + signal.as_raw();
        let code = status.code();
        assert!(
            code == Some(exit) || code == Some(ended),
            "{signal:?}: {code:?}"
        );
    }
}

// ---- Variables that are not text. ----

/// `text` followed by one byte that is no UTF-8.
fn not_text(text: &str) -> OsString {
    OsString::from_vec([text.as_bytes(), b"\xff"].concat())
}

/// A PATH with an entry that is not text before the system's folders.
fn path_not_text() -> OsString {
    OsString::from_vec(b"/nope\xff:/usr/bin:/bin".to_vec())
}

const RUN_WORDS: [&[&str]; 3] = [&["-p", "hi"], &["acp"], &["--mode", "rpc"]];

#[test]
fn an_omp_only_that_is_not_text_starts_no_other_omp() {
    let world = World::new("raw-only");
    for args in RUN_WORDS {
        let out = world
            .lucid()
            .args(args)
            .env("LUCID_OMP_ONLY", not_text(FAKE_OMP))
            .env("LUCID_OMP_BIN", FAKE_OMP)
            .output()
            .expect("run lucid");
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(text(&out.stdout), "", "omp was not started");
        assert!(text(&out.stderr).contains("omp is not installed"));
    }
}

#[test]
fn a_workspace_that_is_not_text_is_not_swapped_for_the_folder_the_user_is_in() {
    let world = World::new("raw-workspace");
    // The folder with these bytes is there; the name as text is another. APFS takes no name that is not
    // text, so on macOS the workspace names no folder, and its sandbox starts omp all the same.
    let there = not_text(&world.dir("project"));
    let mac = cfg!(target_os = "macos");
    if !mac {
        std::fs::create_dir(&there).expect("folder");
    }
    for args in &RUN_WORDS[..2] {
        let out = world
            .lucid()
            .args(*args)
            .env("LUCID_WORKSPACE", &there)
            .output()
            .expect("run lucid");
        let stderr = text(&out.stderr);
        if stderr.contains("exec is NOT runtime-isolated") || (mac && out.status.success()) {
            let seen = Seen::of(&out);
            let at = seen.args.iter().position(|a| a == "--cwd").expect("--cwd");
            assert_eq!(
                seen.args[at + 1],
                format!("{}\u{fffd}", world.dir("project"))
            );
        } else {
            assert_eq!(out.status.code(), Some(1), "{args:?} {stderr}");
            assert_eq!(text(&out.stdout), "", "omp was not started");
        }
    }
}

#[test]
fn a_path_and_a_model_list_that_are_not_text_reach_omp_as_bun_reads_them() {
    let world = World::new("raw-path");
    for args in RUN_WORDS {
        let out = world
            .lucid()
            .args(args)
            .env("PATH", path_not_text())
            .env("LUCID_PERMITTED_MODELS", not_text("a/b"))
            .output()
            .expect("run lucid");
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        let seen = Seen::of(&out);
        assert_eq!(seen.var("PATH"), Some("/nope\u{fffd}:/usr/bin:/bin"));
        assert_eq!(seen.var("LUCID_PERMITTED_MODELS"), Some("a/b\u{fffd}"));
    }
}

// ---- An engine that answers and that this program does not attach to. ----

const NONCE: &str = "0123456789abcdef0123456789abcdef";

/// An engine on a loopback port that answers every request with its nonce, until the test ends.
fn engine_port() -> u16 {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a loopback port");
    let port = listener.local_addr().expect("address").port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let body = format!(r#"{{"ok":true,"nonce":"{NONCE}"}}"#);
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.read(&mut [0; 4096]);
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    port
}

#[test]
fn an_engine_with_an_unseen_process_ends_the_session_with_exit_1_unless_no_engine_is_asked_for() {
    let world = World::new("unseen-engine");
    let port = engine_port();
    // The process number of a program that has ended.
    let mut gone = Command::new("true").spawn().expect("true");
    let pid = gone.id();
    gone.wait().expect("ended");
    let found = EngineDiscovery {
        record: EngineNonceRecord {
            pid,
            port,
            nonce: NONCE.to_owned(),
            version: "test".to_owned(),
            flavor: "lucid".to_owned(),
            started_at: "2026-01-01T00:00:00.000Z".to_owned(),
        },
        token: "secret".to_owned(),
    };
    let data = world.dir("data");
    let folder =
        prepare_discovery_dir(Some(&data), &world.root.join("home")).expect("token folder");
    write_discovery(&discovery_path(&folder, port), &found).expect("discovery file");
    let run = |args: &[&str]| {
        world
            .lucid()
            .args(args)
            .env_remove("LUCID_TUI_ENGINE")
            // Should the engine ever be taken for none, what would be started in its place ends at once.
            .env("LUCID_BUN_BIN", "/bin/false")
            .output()
            .expect("run lucid")
    };

    let out = run(&["-p", "hi"]);
    let lines = own_lines(&out);
    assert_eq!(out.status.code(), Some(1), "{lines:?}");
    assert_eq!(text(&out.stdout), "", "omp was not started");
    let [line] = &lines[..] else {
        panic!("one line: {lines:?}");
    };
    assert!(
        line.starts_with("[lucid] the session does not start: "),
        "{line}"
    );
    assert!(line.contains("not visible here"), "{line}");
    assert!(line.ends_with("or start with --no-engine"), "{line}");

    let out = run(&["--no-engine", "-p", "hi"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(Seen::of(&out).last(2), ["-p", "hi"]);
    assert_eq!(own_lines(&out), Vec::<String>::new());
}

// ---- The folder of the engines' token files. ----

/// An executable script of `world`.
fn script(world: &World, name: &str, text: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let file = world.root.join(name);
    std::fs::write(&file, text).expect("script");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).expect("mode");
    file
}

// A session that runs while an engine publishes does not read the token file, and what it writes into the folder
// is neither on the disk nor there for the next session.
#[test]
fn a_token_file_published_while_a_session_runs_is_not_there_for_it() {
    let world = World::new("engine-folder");
    let (data, home) = (world.dir("data"), world.root.join("home"));
    let engine = engine_files_dir(&home);
    let key = discovery_dir(Some(&data), &home);
    let port = 1;
    let token = discovery_path(&key, port);
    let (started, published) = (
        world.root.join("project/started"),
        world.root.join("project/published"),
    );
    let planted = [key.join("planted"), engine.join("planted")];
    let [in_key, in_engine] = planted.each_ref().map(|p| p.display());
    let there = format!(
        "if [ -e '{in_key}' ] || [ -e '{in_engine}' ]; then echo planted=there; else echo planted=absent; fi"
    );
    let first = script(
        &world,
        "omp-that-reads-and-plants",
        &format!(
            r"#!/bin/sh
: > '{started}'
n=0
until [ -e '{published}' ]; do n=$((n+1)); [ $n -gt 2000 ] && exit 3; sleep 0.01; done
if cat '{token}' >/dev/null 2>&1; then echo token=read; else echo token=absent; fi
mkdir -p '{key}' 2>/dev/null
echo planted 2>/dev/null > '{in_key}'
echo planted 2>/dev/null > '{in_engine}'
{there}
",
            started = started.display(),
            published = published.display(),
            token = token.display(),
            key = key.display(),
        ),
    );
    let second = script(&world, "omp-that-looks", &format!("#!/bin/sh\n{there}\n"));
    let lucid = |omp: &PathBuf| {
        let mut cmd = world.lucid();
        cmd.args(["-p", "hi"])
            .env("LUCID_OMP_ONLY", omp)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    };

    let mut session = lucid(&first).spawn().expect("run lucid");
    let end = Instant::now() + Duration::from_secs(20);
    while !started.exists() {
        if session.try_wait().expect("wait").is_some() || Instant::now() > end {
            let _ = session.kill();
            let out = session.wait_with_output().expect("output");
            panic!("omp did not start: {}", text(&out.stderr));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let found = EngineDiscovery {
        record: EngineNonceRecord {
            pid: std::process::id(),
            port,
            nonce: NONCE.to_owned(),
            version: "test".to_owned(),
            flavor: "lucid".to_owned(),
            started_at: "2026-01-01T00:00:00.000Z".to_owned(),
        },
        token: "secret".to_owned(),
    };
    prepare_discovery_dir(Some(&data), &home).expect("token folder");
    write_discovery(&token, &found).expect("discovery file");
    std::fs::write(&published, "").expect("marker");
    let out = session.wait_with_output().expect("wait");
    let stderr = text(&out.stderr);
    if stderr.contains("exec is NOT runtime-isolated") {
        assert!(
            std::env::var_os("CI").is_none(),
            "no sandbox on a CI machine: {stderr}"
        );
        println!("skipped: {stderr}");
        return;
    }
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    assert_eq!(
        text(&out.stdout),
        "token=absent\nplanted=absent\n",
        "{stderr}"
    );
    assert_eq!(planted.each_ref().map(|p| p.exists()), [false, false]);

    let out = lucid(&second).output().expect("run lucid");
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "planted=absent\n",
        "{}",
        text(&out.stderr)
    );
}

// ---- What the sandbox shows of the folders of the programs a start trusted. ----

/// A file beside the scanner's Python, both outside the home folder and the workspace, is not there for omp.
#[cfg(target_os = "linux")]
#[test]
fn the_folder_of_a_program_outside_the_home_folder_and_the_workspace_is_not_shown_to_omp() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new("beside");
    // Under `/tmp`, which a sandbox has one of its own of: it is seen inside only when it is mounted.
    let elsewhere = PathBuf::from(format!("/tmp/lucid-run-beside-{}", std::process::id()));
    std::fs::create_dir_all(&elsewhere).expect("folder");
    let (python, beside) = (elsewhere.join("python"), elsewhere.join("beside"));
    std::fs::copy(FAKE_SIDECAR, &python).expect("copy");
    std::fs::write(&beside, "not for omp").expect("file");
    let omp = world.root.join("omp-that-looks");
    let script = format!(
        "#!/bin/sh\nif [ -r '{}' ]; then echo beside=read; else echo beside=absent; fi\n",
        beside.display()
    );
    std::fs::write(&omp, script).expect("omp");
    for file in [&python, &omp] {
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(file, mode).expect("mode");
    }
    let out = world
        .lucid()
        .args(["-p", "hi"])
        .env("SCANNER_PYTHON", &python)
        .env("LUCID_OMP_ONLY", &omp)
        .output()
        .expect("run lucid");
    let _ = std::fs::remove_dir_all(&elsewhere);
    let stderr = text(&out.stderr);
    if stderr.contains("exec is NOT runtime-isolated") {
        assert!(
            std::env::var_os("CI").is_none(),
            "no sandbox on a CI machine: {stderr}"
        );
        println!("skipped: {stderr}");
        return;
    }
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    assert_eq!(text(&out.stdout), "beside=absent\n", "{stderr}");
}
