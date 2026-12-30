// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid_base::scanner_sidecar` against sidecars that are really started: `scanner-sidecar/server.py` of
//! this checkout, stand-ins for the ways a sidecar fails, and the TypeScript gate run live through `bun`.
//! The `ts_` tests are those of `harness/security/gate.failclosed.test.ts` and `scanner_client.test.ts`.

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use lucid_base::repo_root::join_path;
use lucid_base::scanner_sidecar::{
    DirSource, Finding, FindingType, GateDecision, GatePolicy, Limits, Scanner, Severity,
    SidecarDir, TrustLabel, choose_sidecar_dir, resolve_sidecar_dir, scan_and_decide,
};
use serde_json::{Value, json};

const ZWSP: char = '\u{200b}';
/// Past the first pause before a restart.
const AFTER_FIRST_PAUSE: Duration = Duration::from_millis(520);
const PROBED: &str = "/repo/scanner-sidecar";

/// A sidecar that does what the text asks for, and notes each of its starts.
const STAND_IN: &str = r#"
import json, os, sys, time
here = os.path.dirname(os.path.abspath(__file__))
with open(os.path.join(here, "starts"), "a") as f:
    f.write("x")

def send(**answer):
    sys.stdout.write(json.dumps(answer) + "\n")
    sys.stdout.flush()

for raw in sys.stdin:
    req = json.loads(raw)
    rid, text = req["id"], req["text"]
    if text == "sleep":
        with open(os.path.join(here, "pid.tmp"), "w") as f:
            f.write(str(os.getpid()))
        os.replace(os.path.join(here, "pid.tmp"), os.path.join(here, "pid"))
        time.sleep(3600)
    if text == "exit":
        sys.exit(3)
    if text == "error":
        send(id=rid, error="scan-failed: ValueError: boom")
    elif text == "malformed":
        send(id=rid, findings="none", scanner_version="fake")
    elif text == "shape":
        finding = {"type": "zero-width", "codepoint": "U+200B", "index": 0, "severity": "severe"}
        send(id=rid, findings=[finding], scanner_version="fake")
    elif text == "wrong-id":
        send(id="s0", findings=[], scanner_version="fake")
    else:
        send(id=rid, findings=[], scanner_version="fake")
"#;

/// A sidecar that answers its first request and then writes clean answers for the one to come, under the ids
/// it can guess, more of them than a client reads ahead. It reads nothing more.
const WRITES_AHEAD: &str = r#"
import json, sys, time
rid = json.loads(sys.stdin.readline())["id"]

def clean(i):
    return json.dumps({"id": i, "findings": [], "scanner_version": "fake"}) + "\n"

# The next count, alone and with the rest of the first id.
guesses = clean("s2") + clean("s2" + rid[2:])
sys.stdout.write(clean(rid) + guesses * 100)
sys.stdout.flush()
time.sleep(3600)
"#;

/// A sidecar that writes a clean answer for a first request at once and reads nothing.
const ANSWERS_UNASKED: &str = r#"
import json, sys, time
sys.stdout.write(json.dumps({"id": "s1", "findings": [], "scanner_version": "fake"}) + "\n")
sys.stdout.flush()
time.sleep(3600)
"#;

/// A sidecar whose first process never answers; every later one answers clean.
const HUNG_ONCE: &str = r#"
import json, os, sys, time
marker = os.path.join(os.path.dirname(os.path.abspath(__file__)), "hung-once")
if not os.path.exists(marker):
    with open(marker, "w") as f:
        f.write(str(os.getpid()))
    time.sleep(3600)
for raw in sys.stdin:
    req = json.loads(raw)
    sys.stdout.write(json.dumps({"id": req["id"], "findings": [], "scanner_version": "fake"}) + "\n")
    sys.stdout.flush()
"#;

/// The checkout this test was built in.
fn repo() -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("repo root");
    let root = root.to_string_lossy();
    // Bun imports nothing from a path that begins with `\\?\`.
    root.strip_prefix(r"\\?\").unwrap_or(&root).to_owned()
}

/// This process's environment, without what would choose another sidecar than the checkout's.
fn env() -> HashMap<String, String> {
    std::env::vars()
        .filter(|(k, _)| k != "LUCID_SCANNER_DIR" && k != "LUCID_SCANNER_BESIDE")
        .collect()
}

/// A folder of one test, gone when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("lucid-base-scan-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch folder");
        Self(dir)
    }

    fn with_server(name: &str, server: &str) -> Self {
        let dir = Self::new(name);
        std::fs::write(dir.0.join("server.py"), server).expect("server.py");
        dir
    }

    fn path(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }

    /// [`env`] with this folder as the sidecar's.
    fn env(&self) -> HashMap<String, String> {
        let mut env = env();
        env.insert("LUCID_SCANNER_DIR".to_owned(), self.path());
        env
    }

    /// How often the stand-in was started.
    fn starts(&self) -> usize {
        std::fs::read_to_string(self.0.join("starts")).map_or(0, |s| s.len())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scanner(env: HashMap<String, String>, timeout: Duration) -> Scanner {
    let limits = Limits {
        timeout,
        ..Limits::default()
    };
    Scanner::new(env, repo(), limits)
}

/// A client whose time is not what a test is about: more than a cold Python needs on a busy machine.
fn patient(env: HashMap<String, String>) -> Scanner {
    scanner(env, Duration::from_secs(30))
}

fn decide(client: &Scanner, text: &str) -> GateDecision {
    scan_and_decide(client, text, &GatePolicy::default())
}

/// The reason of a decision that blocks for want of a scan.
fn unscanned(decision: &GateDecision) -> &str {
    assert!(decision.block(), "{decision:?}");
    assert!(decision.fail_closed(), "{decision:?}");
    let label = decision.trust_label();
    assert_eq!(label, TrustLabel::Quarantined, "{decision:?}");
    let none: &[Finding] = &[];
    assert_eq!(decision.findings(), none, "{decision:?}");
    decision
        .reason()
        .strip_prefix("fail-closed: scan unavailable (")
        .and_then(|r| r.strip_suffix(')'))
        .expect("the reason of a fail-closed decision")
}

fn clean(decision: &GateDecision) {
    assert!(!decision.block(), "{decision:?}");
    assert!(!decision.fail_closed(), "{decision:?}");
    let label = decision.trust_label();
    assert_eq!(label, TrustLabel::Trusted, "{decision:?}");
}

#[cfg(unix)]
fn until(mut pred: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !pred() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "condition not reached"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(unix)]
fn pid(id: u32) -> rustix::process::Pid {
    rustix::process::Pid::from_raw(i32::try_from(id).expect("pid")).expect("pid")
}

#[test]
fn ts_gate_failclosed_clean_text_passes_the_gate() {
    clean(&decide(&patient(env()), "hello world, a normal prompt"));
}

#[test]
fn ts_gate_failclosed_poisoned_text_zero_width_is_blocked_and_quarantined() {
    let d = decide(&patient(env()), &format!("edit{ZWSP}file"));
    assert!(d.block() && !d.fail_closed());
    assert_eq!(d.trust_label(), TrustLabel::Quarantined);
    assert!(
        d.findings()
            .iter()
            .any(|f| f.kind == FindingType::ZeroWidth)
    );
    assert_eq!(
        d.reason(),
        "quarantined: 1 finding(s), max severity exceeds high"
    );
}

#[test]
fn ts_gate_failclosed_killing_the_sidecar_makes_the_gate_block_not_pass() {
    let client = patient(env());
    clean(&decide(&client, "benign"));
    client.stop();
    assert_eq!(client.running_pid(), None);
    // The text is clean, and the decision still blocks: there was no scan.
    let d = decide(&client, "totally benign text with no findings at all");
    assert_eq!(unscanned(&d), "scanner not running");
}

#[cfg(unix)]
#[test]
fn ts_scanner_client_a_sidecar_killed_from_outside_blocks_reports_its_exit_then_is_respawned() {
    let client = patient(env());
    clean(&decide(&client, "benign"));
    let first = client.running_pid().expect("a sidecar");
    rustix::process::kill_process(pid(first), rustix::process::Signal::TERM).expect("kill");
    until(|| client.running_pid().is_none());

    // Inside the pause: still blocked, and the reason names the exit.
    let during = decide(&client, "benign");
    assert_eq!(
        unscanned(&during),
        "scanner not running (last exit: exited code=null signal=SIGTERM; restart pending)"
    );

    std::thread::sleep(AFTER_FIRST_PAUSE);
    clean(&decide(&client, "benign text after the restart"));
    assert_ne!(client.running_pid(), Some(first));
    // A real scanner is back, not a pass-through.
    let poisoned = decide(&client, &format!("edit{ZWSP}file"));
    assert!(poisoned.block() && !poisoned.fail_closed());
}

#[test]
fn ts_scanner_client_stop_is_terminal_a_stopped_client_never_respawns() {
    let dir = Scratch::with_server("stopped", STAND_IN);
    let client = patient(dir.env());
    clean(&decide(&client, "benign"));
    client.stop();
    std::thread::sleep(AFTER_FIRST_PAUSE);
    assert_eq!(unscanned(&decide(&client, "benign")), "scanner not running");
    assert_eq!(client.running_pid(), None);
    assert_eq!(dir.starts(), 1);
}

#[test]
fn ts_scanner_client_a_hung_sidecar_is_killed_on_a_scan_timeout_and_replaced_by_a_later_scan() {
    let dir = Scratch::with_server("hung", HUNG_ONCE);
    let client = scanner(dir.env(), Duration::from_secs(3));
    assert_eq!(
        unscanned(&decide(&client, "benign")),
        "scan timeout after 3000ms"
    );
    #[cfg(unix)]
    {
        let hung = std::fs::read_to_string(dir.0.join("hung-once")).expect("its pid");
        let hung = pid(hung.parse().expect("pid"));
        until(|| rustix::process::test_kill_process(hung) == Err(rustix::io::Errno::SRCH));
    }
    assert_eq!(
        unscanned(&decide(&client, "benign")),
        "scanner not running (last exit: no response within 3000ms, killed; restart pending)"
    );
    std::thread::sleep(AFTER_FIRST_PAUSE);
    clean(&decide(&client, "benign"));
}

fn holds<'a>(dirs: &'a [&'a str]) -> impl Fn(&str) -> bool + 'a {
    move |d| dirs.contains(&d)
}

fn chosen(dir: &str, source: DirSource) -> SidecarDir {
    SidecarDir {
        dir: dir.to_owned(),
        source,
        usable: true,
        note: String::new(),
    }
}

#[test]
fn ts_scanner_client_a_stale_override_loses_to_a_probed_directory_and_the_note_names_it() {
    let r = choose_sidecar_dir(
        Some("/old-install/scanner-sidecar"),
        PROBED,
        holds(&[PROBED]),
    );
    assert_eq!(
        (r.dir.as_str(), r.source, r.usable),
        (PROBED, DirSource::Probe, true)
    );
    assert_eq!(
        r.note,
        "LUCID_SCANNER_DIR /old-install/scanner-sidecar has no server.py, ignored; using the probed /repo/scanner-sidecar"
    );
}

#[test]
fn ts_scanner_client_an_override_that_holds_server_py_wins_over_the_probe() {
    let r = choose_sidecar_dir(
        Some(" /lane/scanner-sidecar "),
        PROBED,
        holds(&["/lane/scanner-sidecar", PROBED]),
    );
    assert_eq!(r, chosen("/lane/scanner-sidecar", DirSource::Env));
}

#[test]
fn ts_scanner_client_with_no_override_the_probe_is_used() {
    let want = chosen(PROBED, DirSource::Probe);
    assert_eq!(choose_sidecar_dir(None, PROBED, holds(&[PROBED])), want);
    assert_eq!(
        choose_sidecar_dir(Some("  "), PROBED, holds(&[PROBED])),
        want
    );
}

#[test]
fn ts_scanner_client_with_neither_usable_the_note_names_every_directory_tried() {
    let both = choose_sidecar_dir(Some("/old-install/scanner-sidecar"), PROBED, holds(&[]));
    assert!(!both.usable);
    assert_eq!(
        both.note,
        "no server.py in LUCID_SCANNER_DIR /old-install/scanner-sidecar nor in the probed /repo/scanner-sidecar"
    );
    let probe_only = choose_sidecar_dir(None, PROBED, holds(&[]));
    assert!(!probe_only.usable);
    assert_eq!(
        probe_only.note,
        "no server.py in the probed /repo/scanner-sidecar (LUCID_SCANNER_DIR is not set)"
    );
}

#[test]
fn ts_scanner_client_a_stale_lucid_scanner_dir_is_ignored_the_repo_sidecar_starts_and_scans() {
    // It exists and holds no server.py.
    let stale = Scratch::new("stale");
    let env = stale.env();
    let r = resolve_sidecar_dir(&env, &repo());
    assert_eq!((r.source, r.usable), (DirSource::Probe, true));
    assert!(r.note.contains(&stale.path()), "{}", r.note);
    let client = patient(env);
    clean(&decide(&client, "benign"));
    assert!(!decide(&client, &format!("edit{ZWSP}file")).fail_closed());
}

#[test]
fn ts_scanner_client_with_no_usable_directory_nothing_is_started_and_every_scan_names_it() {
    let mut env = env();
    env.insert(
        "LUCID_SCANNER_DIR".to_owned(),
        "/gone/scanner-sidecar".to_owned(),
    );
    let client = Scanner::new(env, "/gone/repo", Limits::default());
    let probed = join_path(&["/gone/repo", "scanner-sidecar"]);
    let want = format!(
        "scanner not running (last exit: not started: no server.py in LUCID_SCANNER_DIR \
         /gone/scanner-sidecar nor in the probed {probed}; restart pending)"
    );
    assert_eq!(
        client.scan("benign").map_err(|e| e.to_string()),
        Err(want.clone())
    );
    assert_eq!(client.running_pid(), None);
    assert_eq!(unscanned(&decide(&client, "benign")), want);
    // Past the pause the next try resolves again, finds nothing, and still blocks.
    std::thread::sleep(AFTER_FIRST_PAUSE);
    assert_eq!(unscanned(&decide(&client, "benign")), want);
}

#[cfg(unix)]
#[test]
fn a_sidecar_killed_in_the_middle_of_a_request_blocks_it() {
    let dir = Scratch::with_server("mid", STAND_IN);
    let client = patient(dir.env());
    let start = std::time::Instant::now();
    let decision = std::thread::scope(|scope| {
        let asking = scope.spawn(|| decide(&client, "sleep"));
        let pid_file = dir.0.join("pid");
        until(|| pid_file.exists());
        let id = std::fs::read_to_string(&pid_file).expect("pid file");
        let id = pid(id.parse().expect("pid"));
        rustix::process::kill_process(id, rustix::process::Signal::KILL).expect("kill");
        asking.join().expect("the scan does not panic")
    });
    assert_eq!(
        unscanned(&decision),
        "scanner sidecar unavailable: exited code=null signal=SIGKILL"
    );
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "not the timeout's doing"
    );
    std::thread::sleep(AFTER_FIRST_PAUSE);
    clean(&decide(&client, "benign"));
}

#[test]
fn every_answer_that_is_not_one_for_the_request_blocks() {
    let dir = Scratch::with_server("answers", STAND_IN);
    let client = scanner(dir.env(), Duration::from_secs(5));
    for (text, why) in [
        ("error", "scanner error: scan-failed: ValueError: boom"),
        ("malformed", "malformed scan response"),
        ("shape", "malformed scan response"),
    ] {
        assert_eq!(unscanned(&decide(&client, text)), why, "{text}");
    }
    clean(&decide(&client, "benign"));
    assert_eq!(
        unscanned(&decide(&client, "wrong-id")),
        "scan timeout after 5000ms"
    );
    assert_eq!(client.running_pid(), None);
}

#[test]
fn an_answer_written_before_its_request_is_not_taken_for_it() {
    let dir = Scratch::with_server("ahead", WRITES_AHEAD);
    let client = scanner(dir.env(), Duration::from_secs(10));
    clean(&decide(&client, "benign"));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        unscanned(&decide(&client, &format!("edit{ZWSP}file"))),
        "scan timeout after 10000ms"
    );
}

#[test]
fn an_answer_written_before_the_first_request_is_not_taken_for_it() {
    let dir = Scratch::with_server("unasked", ANSWERS_UNASKED);
    let client = scanner(dir.env(), Duration::from_secs(3));
    assert_eq!(
        unscanned(&decide(&client, &format!("edit{ZWSP}file"))),
        "scan timeout after 3000ms"
    );
}

#[test]
fn a_python_that_cannot_be_started_blocks() {
    for (python, why) in [
        ("/no/such/python", "scanner stdin not writable"),
        (
            "python3",
            "scanner not running (last exit: not started: SCANNER_PYTHON must be the absolute path \
             of Python, and it is python3; restart pending)",
        ),
    ] {
        // A path of this platform: `/no/such/python` is not one on Windows.
        if cfg!(windows) && python.starts_with('/') {
            continue;
        }
        let mut env = env();
        env.insert("SCANNER_PYTHON".to_owned(), python.to_owned());
        assert_eq!(unscanned(&decide(&patient(env), "benign")), why);
    }
}

#[test]
fn the_pause_doubles_while_the_sidecar_keeps_dying_and_starts_over_after_an_answer() {
    let dir = Scratch::with_server("pause", STAND_IN);
    let client = patient(dir.env());
    let exited = "scanner sidecar unavailable: exited code=3 signal=null";
    let waiting = "scanner not running (last exit: exited code=3 signal=null; restart pending)";
    assert_eq!(unscanned(&decide(&client, "exit")), exited);
    std::thread::sleep(AFTER_FIRST_PAUSE);
    assert_eq!(unscanned(&decide(&client, "exit")), exited);
    assert_eq!(dir.starts(), 2);
    // The second pause is 1 s: half of it is not enough.
    std::thread::sleep(AFTER_FIRST_PAUSE);
    assert_eq!(unscanned(&decide(&client, "benign")), waiting);
    assert_eq!(dir.starts(), 2);
    std::thread::sleep(AFTER_FIRST_PAUSE);
    clean(&decide(&client, "benign"));
    assert_eq!(dir.starts(), 3);
    // After an answer the pause is the first one again.
    assert_eq!(unscanned(&decide(&client, "exit")), exited);
    std::thread::sleep(AFTER_FIRST_PAUSE);
    clean(&decide(&client, "benign"));
    assert_eq!(dir.starts(), 4);
}

#[test]
fn calls_from_many_threads_each_get_the_answer_for_their_own_text() {
    let client = patient(env());
    std::thread::scope(|scope| {
        for i in 0..8 {
            let client = &client;
            scope.spawn(move || {
                let poisoned = i % 2 == 0;
                let text = if poisoned {
                    format!("edit{ZWSP}file {i}")
                } else {
                    format!("edit file {i}")
                };
                let d = decide(client, &text);
                assert!(!d.fail_closed(), "{d:?}");
                assert_eq!(d.block(), poisoned, "{d:?}");
            });
        }
    });
}

#[test]
fn a_text_full_of_findings_gets_its_decision_from_them() {
    // Its answer is over 1 MiB long.
    let d = decide(&patient(env()), &ZWSP.to_string().repeat(20_000));
    assert!(d.block() && !d.fail_closed(), "{}", d.reason());
    assert_eq!(d.findings().len(), 20_000);
}

/// The engine of [`the_sidecar_ends_with_its_engine`]: it scans once and exits without dropping anything.
#[cfg(unix)]
#[test]
#[ignore = "run by the_sidecar_ends_with_its_engine"]
fn an_engine_that_exits_without_a_goodbye() {
    let Ok(out) = std::env::var("LUCID_TEST_PID_FILE") else {
        return;
    };
    let client = patient(env());
    clean(&decide(&client, "benign"));
    let id = client.running_pid().expect("a sidecar");
    std::fs::write(out, id.to_string()).expect("pid file");
    std::process::exit(0);
}

#[cfg(unix)]
#[test]
fn the_sidecar_ends_with_its_engine() {
    let dir = Scratch::new("engine");
    let pid_file = dir.0.join("pid");
    let status = Command::new(std::env::current_exe().expect("this test program"))
        .args([
            "--exact",
            "an_engine_that_exits_without_a_goodbye",
            "--ignored",
        ])
        .env("LUCID_TEST_PID_FILE", &pid_file)
        .stdout(Stdio::null())
        .status()
        .expect("the engine runs");
    assert!(status.success(), "{status}");
    let id = std::fs::read_to_string(&pid_file).expect("the engine scanned");
    let id = pid(id.parse().expect("pid"));
    until(|| rustix::process::test_kill_process(id) == Err(rustix::io::Errno::SRCH));
}

/// The engine of [`a_thread_that_cannot_be_started_blocks_and_leaves_no_sidecar_behind`]: no thread of it can
/// be started, as in a passing shortage.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "run by a_thread_that_cannot_be_started_blocks_and_leaves_no_sidecar_behind"]
fn an_engine_without_threads() {
    let Ok(folder) = std::env::var("LUCID_TEST_SIDECAR_DIR") else {
        return;
    };
    let mut env = env();
    env.insert("LUCID_SCANNER_DIR".to_owned(), folder);
    let client = patient(env);
    let no_child = || {
        let waited = rustix::process::waitpid(None, rustix::process::WaitOptions::NOHANG);
        assert_eq!(
            waited.err(),
            Some(rustix::io::Errno::CHILD),
            "a sidecar is left"
        );
    };
    let refused = "scanner stdin not writable";
    assert_eq!(unscanned(&decide(&client, "benign")), refused);
    no_child();
    let waiting = unscanned(&decide(&client, "benign")).to_owned();
    assert!(
        waiting.starts_with("scanner not running (last exit: spawn error: "),
        "{waiting}"
    );
    std::thread::sleep(AFTER_FIRST_PAUSE);
    assert_eq!(unscanned(&decide(&client, "benign")), refused);
    no_child();
}

#[cfg(target_os = "linux")]
#[test]
fn a_thread_that_cannot_be_started_blocks_and_leaves_no_sidecar_behind() {
    let dir = Scratch::with_server("threads", STAND_IN);
    let out = Command::new(std::env::current_exe().expect("this test program"))
        .args([
            "--exact",
            "an_engine_without_threads",
            "--ignored",
            "--nocapture",
        ])
        .env("LUCID_TEST_SIDECAR_DIR", dir.path())
        // No thread gets a stack this big; the test program then runs its test on the main thread.
        .env("RUST_MIN_STACK", (1_u64 << 50).to_string())
        .output()
        .expect("the engine runs");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && said.contains("1 passed"),
        "{said}{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Runs the TypeScript gate on `steps` (`{text, at, demote}` or `{sleep}`) with one `ScannerClient` and
/// returns its decisions.
fn typescript(env: &HashMap<String, String>, timeout: Duration, steps: &[Value]) -> Vec<Value> {
    let script = format!(
        r"
const {{ ScannerClient }} = await import({client});
const {{ scanAndDecide }} = await import({gate});
const {{ timeoutMs, steps }} = JSON.parse(await Bun.stdin.text());
const client = new ScannerClient({{ timeoutMs }});
client.start();
const out = [];
for (const s of steps) {{
  if (s.sleep) await Bun.sleep(s.sleep);
  else out.push(await scanAndDecide(client, s.text, {{ blockAtOrAbove: s.at, nonBlockingTypes: new Set(s.demote) }}));
}}
client.stop();
process.stdout.write(JSON.stringify(out));
",
        client = json!(format!("{}/harness/security/scanner_client.ts", repo())),
        gate = json!(format!("{}/harness/security/gate.ts", repo())),
    );
    let mut child = Command::new("bun")
        .args(["-e", &script])
        .env_clear()
        .envs(env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("bun is on PATH");
    let input =
        json!({ "timeoutMs": u64::try_from(timeout.as_millis()).expect("ms"), "steps": steps });
    child
        .stdin
        .take()
        .expect("piped")
        .write_all(input.to_string().as_bytes())
        .expect("bun reads its input");
    let out = child.wait_with_output().expect("bun exits");
    assert!(out.status.success(), "bun failed: {}", out.status);
    serde_json::from_slice(&out.stdout).expect("bun prints JSON")
}

/// Whether the two decided the same: the verdict, the reason, the label and every finding.
fn assert_same(ours: &GateDecision, theirs: &Value, of: &str) {
    assert_eq!(
        (
            ours.block(),
            ours.reason(),
            ours.trust_label().as_str(),
            ours.fail_closed()
        ),
        (
            theirs["block"].as_bool().expect("block"),
            theirs["reason"].as_str().expect("reason"),
            theirs["trustLabel"].as_str().expect("trustLabel"),
            theirs["failClosed"].as_bool().expect("failClosed"),
        ),
        "{of}"
    );
    let findings: Vec<Finding> =
        serde_json::from_value(theirs["findings"].clone()).expect("findings");
    assert_eq!(ours.findings(), findings, "{of}");
}

/// xorshift64*: the same texts on every run.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let x = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D);
        usize::try_from(x % u64::try_from(n).expect("small")).expect("below n")
    }
}

/// Pieces that are fine, and pieces the scanner has something to say about.
const CLEAN: &[&str] = &[
    "hello",
    " ",
    "world",
    "edit file",
    "\n",
    "\r\n",
    "\t",
    "\0",
    "\"",
    "\\",
    "{[",
    "]}",
    "\u{85}",
    "\u{2028}",
    "\u{7f}",
    "Δv",
    "5μm",
    "Σλ",
    "Привет",
    "日本語",
    "العربية",
    "🙂",
    "𝔸",
    "é",
    "e\u{301}",
];
const HOSTILE: &[&str] = &[
    "\u{200b}",
    "\u{200d}",
    "\u{2060}",
    "\u{feff}",
    "\u{180e}",
    "\u{202e}",
    "\u{2066}",
    "\u{2069}",
    "\u{e0041}",
    "\u{e007f}",
    "\u{e000}",
    "\u{f0000}",
    "\u{10fffd}",
    "\u{ad}",
    "\u{200e}",
    "\u{600}",
    "p\u{430}ypal",
    "g\u{3bf}\u{3bf}gle",
    "\u{435}xec",
    "👩\u{200d}💻",
];

#[test]
fn diff_the_typescript_gate_decides_the_same_on_generated_texts() {
    const POLICIES: [(Severity, &[FindingType]); 4] = [
        (Severity::High, &[]),
        (Severity::High, &[FindingType::MixedScriptHomoglyph]),
        (Severity::Critical, &[]),
        (
            Severity::Info,
            &[FindingType::ZeroWidth, FindingType::PrivateUseArea],
        ),
    ];
    let demoted = |types: &[FindingType]| -> Vec<&str> {
        types
            .iter()
            .map(|t| match t {
                FindingType::MixedScriptHomoglyph => "mixed-script-homoglyph",
                FindingType::ZeroWidth => "zero-width",
                FindingType::PrivateUseArea => "private-use-area",
                other => panic!("no name for {other:?}"),
            })
            .collect()
    };
    let mut rng = Rng(0x5CA_77E12);
    let mut texts = vec![String::new()];
    for i in 0..400 {
        // Every other text is clean.
        let hostile = if i % 2 == 0 { HOSTILE.len() } else { 0 };
        let text = (0..rng.below(24))
            .map(|_| {
                let at = rng.below(CLEAN.len() + hostile);
                CLEAN.get(at).unwrap_or_else(|| &HOSTILE[at - CLEAN.len()])
            })
            .copied()
            .collect();
        texts.push(text);
    }
    texts.push("a\u{e000} ".repeat(15_000));
    let cases: Vec<(&str, GatePolicy<'_>)> = texts
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let (block_at_or_above, non_blocking) = POLICIES[i / 2 % POLICIES.len()];
            let policy = GatePolicy {
                block_at_or_above,
                non_blocking,
            };
            (text.as_str(), policy)
        })
        .collect();
    let steps: Vec<Value> = cases
        .iter()
        .map(|(text, p)| {
            json!({ "text": text, "at": p.block_at_or_above.as_str(), "demote": demoted(p.non_blocking) })
        })
        .collect();

    let timeout = Duration::from_secs(30);
    let theirs = typescript(&env(), timeout, &steps);
    assert_eq!(theirs.len(), cases.len());
    let client = scanner(env(), timeout);
    let mut verdicts = [0; 3];
    for ((text, policy), theirs) in cases.iter().zip(&theirs) {
        let ours = scan_and_decide(&client, text, policy);
        assert!(!ours.fail_closed(), "{}", ours.reason());
        assert_same(&ours, theirs, &format!("{text:?} {policy:?}"));
        verdicts[match ours.trust_label() {
            TrustLabel::Trusted => 0,
            TrustLabel::Suspicious => 1,
            TrustLabel::Quarantined => 2,
        }] += 1;
    }
    assert!(verdicts.iter().all(|&n| n > 20), "{verdicts:?}");
}

#[test]
fn diff_the_typescript_gate_fails_closed_with_the_same_reasons() {
    let timeout = Duration::from_secs(3);
    let text = |t: &str| json!({ "text": t, "at": "high", "demote": [] });
    // The pauses let the TypeScript client see the end of its sidecar, and then let the restart come due.
    let settle = json!({ "sleep": 150 });
    let restart = json!({ "sleep": 700 });
    let steps = [
        text("benign"),
        text("error"),
        text("malformed"),
        text("wrong-id"),
        settle.clone(),
        text("benign"),
        restart.clone(),
        text("benign"),
        text("exit"),
        settle,
        text("benign"),
        restart,
        text("benign"),
    ];
    let theirs_dir = Scratch::with_server("diff-ts", STAND_IN);
    let theirs = typescript(&theirs_dir.env(), timeout, &steps);
    let ours_dir = Scratch::with_server("diff-rs", STAND_IN);
    let client = scanner(ours_dir.env(), timeout);
    let mut theirs = theirs.iter();
    let mut blocked = 0;
    for step in &steps {
        if let Some(ms) = step["sleep"].as_u64() {
            std::thread::sleep(Duration::from_millis(ms));
            continue;
        }
        let asked = step["text"].as_str().expect("text");
        let ours = decide(&client, asked);
        blocked += u32::from(ours.block());
        assert_same(&ours, theirs.next().expect("a decision each"), asked);
    }
    assert_eq!(blocked, 6);
}
