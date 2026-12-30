// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The common lock between real processes: this crate, and `desktop/common_lock.ts` under Bun and Node. Every process is
//! started here, in a temporary folder. Children speak the lines of `desktop/scripts/common_lock_child.ts`.
//!
//! Bun must be on the PATH. Node takes part when it can run the module (built-in `SQLite` and TypeScript); every test
//! prints the systems it ran on.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::time::{Duration, Instant};

use lucid_base::common_lock::{
    APP_ENDPOINT, APP_LOCK, AppLock, FileLock, app_lock, group_lock, group_lock_shared,
};

/// Only bounds a failure: no result depends on it.
const PATIENCE: Duration = Duration::from_secs(60);
const LONG: Duration = Duration::from_secs(30);
const SHORT: Duration = Duration::from_millis(300);

/// Into the log of a passing run too: the harness only captures the print macros.
fn note(line: &str) {
    let _ = writeln!(std::io::stderr(), "{line}");
}

struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("lucid-common-lock-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        Self(dir)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Runtime {
    Rust,
    Bun,
    Node,
}

static RUNTIMES: LazyLock<Vec<Runtime>> = LazyLock::new(|| {
    let node = Command::new("node")
        .args(["-e", "process.exit(process.features.typescript && process.getBuiltinModule('node:sqlite') ? 0 : 1)"])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    let mut all = vec![Runtime::Rust, Runtime::Bun];
    if node {
        all.push(Runtime::Node);
    }
    note(&format!("common lock on {}: {all:?}", std::env::consts::OS));
    all
});

/// Every holder with every second process.
fn pairs() -> impl Iterator<Item = (Runtime, Runtime)> {
    RUNTIMES
        .iter()
        .flat_map(|&a| RUNTIMES.iter().map(move |&b| (a, b)))
}

struct Proc {
    child: Child,
    stdin: ChildStdin,
    said: mpsc::Receiver<String>,
}

impl Proc {
    /// A started process that waits for "go".
    fn new(runtime: Runtime, mode: &str, dir: &Path, wait: Duration, value: &str) -> Self {
        let mut cmd = if runtime == Runtime::Rust {
            let mut c = Command::new(std::env::current_exe().expect("test binary"));
            c.args(["child", "--exact", "--ignored", "--nocapture"]);
            c
        } else {
            let mut c = Command::new(if runtime == Runtime::Bun {
                "bun"
            } else {
                "node"
            });
            c.arg(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../desktop/scripts/common_lock_child.ts"),
            );
            c
        };
        let ms = wait.as_millis().to_string();
        let dir = dir.to_str().expect("UTF-8 temp dir");
        if runtime == Runtime::Rust {
            cmd.env("COMMON_LOCK_CHILD", [mode, dir, &ms, value].join("\n"));
        } else {
            cmd.args([mode, dir, &ms, value]);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(if runtime == Runtime::Node {
                Stdio::null() // its "SQLite is experimental" warning
            } else {
                Stdio::inherit()
            })
            .spawn()
            .unwrap_or_else(|e| panic!("{runtime:?} must be installed: {e}"));
        let stdin = child.stdin.take().expect("piped");
        let out = BufReader::new(child.stdout.take().expect("piped"));
        let (tx, said) = mpsc::channel();
        std::thread::spawn(move || {
            for line in out.lines().map_while(Result::ok) {
                // The test harness writes "test child ... " before the first line.
                if let Some((_, l)) = line.split_once("@@") {
                    let _ = tx.send(l.to_owned());
                }
            }
        });
        let p = Self { child, stdin, said };
        assert_eq!(p.hear(), "ready", "{runtime:?}");
        p
    }
    fn say(&mut self, line: &str) {
        writeln!(self.stdin, "{line}").expect("child is alive");
    }
    fn hear(&self) -> String {
        self.said.recv_timeout(PATIENCE).expect("child answers")
    }
    /// Starts a process, lets it ask for the lock and returns its answer too.
    fn ask(r: Runtime, mode: &str, dir: &Path, wait: Duration, value: &str) -> (Self, String) {
        let mut p = Self::new(r, mode, dir, wait, value);
        p.say("go");
        let answer = p.hear();
        (p, answer)
    }
    /// Ends it hard: no destructor, no exit handler.
    fn kill(mut self) {
        self.child.kill().expect("kill our own child");
        self.child.wait().expect("reap our own child");
    }
}
impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Not a test: the Rust process the others start.
#[test]
#[ignore = "started by the other tests"]
fn child() {
    // Run by hand with --ignored: nothing to do.
    let Ok(spec) = std::env::var("COMMON_LOCK_CHILD") else {
        return;
    };
    let say = |s: &str| {
        let mut out = std::io::stdout().lock();
        writeln!(out, "@@{s}")
            .and_then(|()| out.flush())
            .expect("stdout");
    };
    let [mode, dir, ms, value] = spec.split('\n').collect::<Vec<_>>()[..] else {
        panic!("bad spec {spec:?}")
    };
    let (dir, wait) = (
        Path::new(dir),
        Duration::from_millis(ms.parse().expect("ms")),
    );
    let then = Arc::new(Mutex::new("take".to_owned()));
    let mut group: Option<FileLock> = None;
    let mut app: Option<AppLock> = None;
    say("ready");
    for line in std::io::stdin().lines().map_while(Result::ok) {
        // `group` and `tries` want a group alone, `shared` and `shares` beside others.
        let take: fn(&Path, &str, Duration) -> std::io::Result<Option<FileLock>> =
            if mode.starts_with("share") {
                group_lock_shared
            } else {
                group_lock
            };
        match (line.as_str(), mode) {
            ("go", "group" | "shared") => match take(dir, value, wait) {
                Ok(got) => {
                    say(match &got {
                        // A sharer that found another one.
                        Some(lock) if lock.joined() => "joined",
                        Some(_) => "primary",
                        None => "held",
                    });
                    group = got;
                }
                Err(e) => say(&format!("error {e}")),
            },
            ("go", "tries" | "shares") => {
                let (mut won, mut errors) = (0, Vec::new());
                let end = std::time::Instant::now() + wait;
                while std::time::Instant::now() < end {
                    match take(dir, value, Duration::ZERO) {
                        Ok(got) => won += usize::from(got.is_some()),
                        Err(e) => errors.push(e.to_string()),
                    }
                }
                say(&format!("{} {errors:?}", won > 0));
            }
            ("go", _) => {
                let then = Arc::clone(&then);
                let on_second = move |argv: Vec<String>| {
                    let then = then.lock().expect("then").clone();
                    if then == "throw" {
                        // Unwinds as a panic does, without the report that reads like a failed test.
                        std::panic::resume_unwind(Box::new("this helper fails on purpose"));
                    }
                    if then == "slow" {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    let taken = then != "refuse";
                    let word = if taken { "second" } else { "refused" };
                    say(&format!("{word} {}", argv.join(" ")));
                    taken
                };
                match app_lock(dir, &[value.to_owned()], wait, on_second) {
                    Ok(got) => {
                        say(match &got {
                            AppLock::Primary(g) if g.unreachable().is_some() => {
                                "primary unreachable"
                            }
                            AppLock::Primary(_) => "primary",
                            AppLock::HandedOver => "handed-over",
                            AppLock::Held => "held",
                        });
                        app = Some(got);
                    }
                    Err(e) => say(&format!("error {e}")),
                }
            }
            (what @ ("take" | "slow" | "refuse" | "throw"), _) => {
                what.clone_into(&mut then.lock().expect("then"));
                say(what);
            }
            ("release", _) => {
                drop((group.take(), app.take()));
                say("released");
            }
            _ => panic!("unknown line {line:?}"),
        }
    }
}

#[test]
fn second_app_hands_its_arguments_over_and_the_lock_can_be_released() {
    for (a, b) in pairs() {
        let dir = Dir::new();
        let (mut first, got) = Proc::ask(a, "app", &dir.0, LONG, "first");
        assert_eq!(got, "primary", "{a:?} alone");
        let link = "lucid://auth?token=t\u{e9}\u{1f600}";
        let (_second, got) = Proc::ask(b, "app", &dir.0, LONG, link);
        assert_eq!(got, "handed-over", "{b:?} after {a:?}");
        assert_eq!(first.hear(), format!("second {link}"), "{b:?} to {a:?}");
        first.say("release");
        assert_eq!(first.hear(), "released");
        assert!(
            !dir.0.join(APP_ENDPOINT).exists(),
            "{a:?} removes its endpoint"
        );
        // The first process still runs, but no longer holds the lock.
        let (_third, got) = Proc::ask(b, "app", &dir.0, LONG, "third");
        assert_eq!(got, "primary", "{b:?} after {a:?} released");
    }
}

#[test]
fn a_killed_holder_leaves_nothing_that_stops_the_next() {
    for (a, b) in pairs() {
        let dir = Dir::new();
        let (first, got) = Proc::ask(a, "app", &dir.0, LONG, "first");
        assert_eq!(got, "primary");
        first.kill();
        assert!(
            dir.0.join(APP_ENDPOINT).exists(),
            "a crash leaves the endpoint"
        );
        // No waiting time at all: the lock went with the process.
        let (_next, got) = Proc::ask(b, "app", &dir.0, Duration::ZERO, "next");
        assert_eq!(got, "primary", "{b:?} after {a:?} was killed");
    }
}

/// 200 rounds in one folder. The winner is killed each time, so all but the first start on what a crash left.
fn race(a: Runtime, b: Runtime) {
    if !RUNTIMES.contains(&a) || !RUNTIMES.contains(&b) {
        note(&format!(
            "skipped: {a:?} or {b:?} cannot run the module here"
        ));
        return;
    }
    let dir = Dir::new();
    let mut wins = [0, 0];
    for round in 0..200_usize {
        let mut p = [(a, "a"), (b, "b")].map(|(r, name)| Proc::new(r, "app", &dir.0, LONG, name));
        // Both are up and waiting. Take turns at who hears it first, and move the other's start over the first 4 ms,
        // so that the rounds cover every overlap of the two. Who wins may depend on it, that one wins may not.
        let first = round % 2;
        let offset = Duration::from_micros(20 * u64::try_from(round).expect("small"));
        p[first].say("go");
        let told = Instant::now();
        while told.elapsed() < offset {
            std::hint::spin_loop();
        }
        p[1 - first].say("go");
        // The winner says "primary" and "second <name of the other>", in either order: it can hear the other on its
        // listening thread before its own `app_lock` call has returned.
        let mut said = [p[0].hear(), p[1].hear()];
        let early = said
            .iter()
            .position(|s| s.starts_with("second "))
            .map(|i| std::mem::replace(&mut said[i], p[i].hear()));
        let winner = said.iter().position(|s| s == "primary");
        let winner = winner.unwrap_or_else(|| panic!("round {round}: nobody won: {said:?}"));
        assert_eq!(said[1 - winner], "handed-over", "round {round}: {said:?}");
        assert_eq!(
            early.unwrap_or_else(|| p[winner].hear()),
            ["second b", "second a"][winner],
            "round {round}"
        );
        wins[winner] += 1;
        let [pa, pb] = p;
        (if winner == 0 { pa } else { pb }).kill();
    }
    note(&format!(
        "200 rounds, won by {a:?} {}, by {b:?} {}",
        wins[0], wins[1]
    ));
}

#[test]
fn race_rust_bun() {
    race(Runtime::Rust, Runtime::Bun);
}
#[test]
fn race_rust_node() {
    race(Runtime::Rust, Runtime::Node);
}
#[test]
fn race_bun_node() {
    race(Runtime::Bun, Runtime::Node);
}
#[test]
fn race_rust_rust() {
    race(Runtime::Rust, Runtime::Rust);
}

/// A stopped process keeps the lock: the second must neither start nor wait forever.
#[cfg(unix)]
#[test]
fn a_suspended_holder_still_holds() {
    use rustix::process::{Pid, Signal, kill_process};
    for (a, b) in pairs() {
        let dir = Dir::new();
        let (first, got) = Proc::ask(a, "app", &dir.0, LONG, "first");
        assert_eq!(got, "primary");
        let pid = Pid::from_child(&first.child);
        kill_process(pid, Signal::STOP).expect("stop our own child");
        let (_second, got) = Proc::ask(b, "app", &dir.0, SHORT, "second");
        assert_eq!(got, "held", "{b:?} while {a:?} is stopped");
        kill_process(pid, Signal::CONT).expect("continue our own child");
        let (_third, got) = Proc::ask(b, "app", &dir.0, LONG, "third");
        assert_eq!(got, "handed-over", "{b:?} after {a:?} went on");
        // The stopped process may also find what the second sent before it gave up.
        while first.hear() != "second third" {}
        kill_process(pid, Signal::STOP).expect("stop our own child");
        // The fourth is already waiting for the hung holder when that is ended.
        let mut fourth = Proc::new(b, "app", &dir.0, LONG, "fourth");
        fourth.say("go");
        first.kill();
        assert_eq!(fourth.hear(), "primary", "{b:?} after {a:?} was ended");
    }
}

/// The same question without signals, so it also runs on Windows: held, but the port belongs to somebody else.
#[test]
fn a_wrong_or_silent_listener_gets_no_arguments() {
    for &r in RUNTIMES.iter() {
        for greeting in ["", "not the greeting\n"] {
            let dir = Dir::new();
            let _lock = FileLock::try_acquire(&dir.0.join(APP_LOCK))
                .expect("lock")
                .expect("free");
            let stranger = TcpListener::bind("127.0.0.1:0").expect("bind");
            let port = stranger.local_addr().expect("addr").port();
            let hello = "0".repeat(greeting.len().max(2) - 1);
            let text = format!(r#"{{"v":1,"port":{port},"hello":"{hello}","key":"k"}}"#);
            std::fs::write(dir.0.join(APP_ENDPOINT), text).expect("endpoint");
            let mut p = Proc::new(r, "app", &dir.0, SHORT, "secret");
            p.say("go");
            let (mut s, _) = stranger.accept().expect("a caller");
            s.write_all(greeting.as_bytes()).expect("greet");
            let mut got = Vec::new();
            // A reset instead of an end is fine too: what counts is what came before it.
            let _ = std::io::Read::read_to_end(&mut s, &mut got);
            assert!(got.is_empty(), "{r:?} sent {got:?}");
            drop(stranger);
            assert_eq!(p.hear(), "held", "{r:?}");
        }
    }
}

/// Damaged, future and missing endpoints mean "no answer", never "free".
#[test]
fn a_bad_endpoint_is_not_a_free_lock() {
    let dir = Dir::new();
    let _lock = FileLock::try_acquire(&dir.0.join(APP_LOCK))
        .expect("lock")
        .expect("free");
    for text in [
        None,
        Some(""),
        Some("{"),
        Some("null"),
        Some("[]"),
        Some(r#"{"v":2,"port":1,"hello":"h","key":"k"}"#),
        Some(r#"{"v":1,"port":70000,"hello":"h","key":"k"}"#),
        Some(r#"{"v":1,"port":"1","hello":"h","key":"k"}"#),
        Some(r#"{"v":1,"port":1,"hello":7,"key":"k"}"#),
    ] {
        if let Some(t) = text {
            std::fs::write(dir.0.join(APP_ENDPOINT), t).expect("endpoint");
        }
        for &r in RUNTIMES.iter() {
            let (_p, got) = Proc::ask(r, "app", &dir.0, Duration::from_millis(50), "x");
            assert_eq!(got, "held", "{r:?} with {text:?}");
        }
    }
}

/// Where the holder listens, and its key.
fn address(dir: &Path) -> (String, String) {
    let text = std::fs::read_to_string(dir.join(APP_ENDPOINT)).expect("endpoint");
    let to: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    let key = to["key"].as_str().expect("key").to_owned();
    (format!("127.0.0.1:{}", to["port"]), key)
}

/// A caller of our own that has been greeted.
fn greeted(addr: &str) -> BufReader<TcpStream> {
    let s = TcpStream::connect(addr).expect("connect");
    s.set_read_timeout(Some(PATIENCE)).expect("timeout");
    let mut s = BufReader::new(s);
    let n = s.read_line(&mut String::new()).expect("greeting");
    assert_eq!(n, 65, "64 characters and the line end");
    s
}

/// Sends the key and a message; what the holder answers.
fn send(s: &mut BufReader<TcpStream>, key: &str, message: &str) -> String {
    // The holder may close before it has read all: what counts is its answer.
    let _ = s
        .get_mut()
        .write_all(format!("{key}\n{message}\n").as_bytes());
    let mut got = String::new();
    let _ = s.read_line(&mut got);
    got
}

/// A holder that has released says `ok` to nobody, however far the caller had come.
#[test]
fn a_released_holder_takes_no_arguments() {
    for &r in RUNTIMES.iter() {
        let dir = Dir::new();
        let (mut first, got) = Proc::ask(r, "app", &dir.0, LONG, "first");
        assert_eq!(got, "primary");
        let (addr, key) = address(&dir.0);
        let mut late = greeted(&addr);
        first.say("release");
        assert_eq!(first.hear(), "released");
        assert_eq!(send(&mut late, &key, r#"{"argv":["late"]}"#), "", "{r:?}");
        first.say("go");
        assert_eq!(first.hear(), "primary", "{r:?} did not hear the late one");
    }
}

/// While the holder starts or quits it refuses, and the second one takes over as soon as it can.
#[test]
fn a_holder_can_refuse_and_the_second_takes_over_when_it_ends() {
    for (a, b) in pairs() {
        let dir = Dir::new();
        let (mut first, got) = Proc::ask(a, "app", &dir.0, LONG, "first");
        assert_eq!(got, "primary");
        first.say("refuse");
        assert_eq!(first.hear(), "refuse");
        let (_gave_up, got) = Proc::ask(b, "app", &dir.0, SHORT, "short");
        assert_eq!(got, "held", "{b:?} refused by {a:?}");
        let mut second = Proc::new(b, "app", &dir.0, LONG, "second");
        second.say("go");
        while first.hear() != "refused second" {}
        first.say("release");
        while first.hear() != "released" {}
        assert_eq!(second.hear(), "primary", "{b:?} after {a:?}");
    }
}

/// A failure in the app's own code does not count as taken, and later launches are still heard.
#[test]
fn a_failing_callback_does_not_end_the_listening() {
    for &r in RUNTIMES.iter() {
        let dir = Dir::new();
        let (mut first, got) = Proc::ask(r, "app", &dir.0, LONG, "first");
        assert_eq!(got, "primary");
        first.say("throw");
        assert_eq!(first.hear(), "throw");
        let (_second, got) = Proc::ask(Runtime::Rust, "app", &dir.0, SHORT, "second");
        assert_eq!(got, "held", "{r:?}");
        first.say("take");
        // A try of the second launch that the holder had not got to when it gave up can be taken from now on,
        // before or after anything else the holder says.
        let next = |first: &Proc| {
            std::iter::repeat_with(|| first.hear())
                .find(|l| l != "second second")
                .expect("endless")
        };
        assert_eq!(next(&first), "take");
        let (_third, got) = Proc::ask(Runtime::Rust, "app", &dir.0, LONG, "third");
        assert_eq!(got, "handed-over", "{r:?}");
        assert_eq!(next(&first), "second third", "{r:?}");
    }
}

/// The app may let go while it is being asked; the caller then becomes the app.
#[test]
fn the_guard_can_be_dropped_inside_the_callback() {
    let dir = Dir::new();
    let guard = Arc::new(Mutex::new(None));
    let to_drop = Arc::clone(&guard);
    let first = app_lock(&dir.0, &[], LONG, move |_| {
        drop(to_drop.lock().expect("guard").take());
        true
    });
    *guard.lock().expect("guard") = Some(first.expect("first"));
    let second = app_lock(&dir.0, &[], LONG, |_| true).expect("second");
    assert!(matches!(second, AppLock::Primary(_)), "{second:?}");
}

/// The largest message arrives, one byte more does not, even with the key.
#[test]
fn a_message_over_the_limit_is_dropped() {
    for &r in RUNTIMES.iter() {
        let dir = Dir::new();
        let (first, got) = Proc::ask(r, "app", &dir.0, LONG, "first");
        assert_eq!(got, "primary");
        let (addr, key) = address(&dir.0);
        let frame = r#"{"argv":[""]}"#.len();
        for (extra, answer) in [(1, ""), (0, "ok\n")] {
            let text = "x".repeat(64 * 1024 - frame + extra);
            let message = format!(r#"{{"argv":["{text}"]}}"#);
            assert_eq!(send(&mut greeted(&addr), &key, &message), answer, "{r:?}");
        }
        // The first thing heard is the one that fits.
        let heard = first.hear();
        assert_eq!(heard.len(), "second ".len() + 64 * 1024 - frame, "{r:?}");
    }
}

/// Winning the lock is enough to be the app, even when no later launch can find it.
#[test]
fn without_an_address_the_winner_still_starts() {
    for &r in RUNTIMES.iter() {
        let dir = Dir::new();
        // A folder with something in it: it can be neither removed nor replaced.
        std::fs::create_dir_all(dir.0.join(APP_ENDPOINT).join("x")).expect("mkdir");
        let (_first, got) = Proc::ask(r, "app", &dir.0, LONG, "first");
        assert_eq!(got, "primary unreachable", "{r:?}");
        let (_second, got) = Proc::ask(r, "app", &dir.0, SHORT, "second");
        assert_eq!(got, "held", "{r:?}");
        let mut left: Vec<_> = std::fs::read_dir(&dir.0)
            .expect("list")
            .map(|e| e.expect("entry").file_name())
            .collect();
        left.sort();
        assert_eq!(left, [APP_ENDPOINT, APP_LOCK], "{r:?} left nothing else");
    }
}

/// A lock file that cannot be written is an error for everybody, never a lock for everybody.
#[test]
fn a_read_only_lock_file_is_an_error() {
    let dir = Dir::new();
    let path = dir.0.join(APP_LOCK);
    let file = std::fs::File::create(&path).expect("create");
    let mut mode = file.metadata().expect("stat").permissions();
    mode.set_readonly(true);
    file.set_permissions(mode).expect("chmod");
    drop(file);
    // Root may write to it all the same; nothing to check there.
    if std::fs::OpenOptions::new().write(true).open(&path).is_ok() {
        note("skipped: this user can write to a read-only file");
        return;
    }
    for &r in RUNTIMES.iter() {
        let (_p, got) = Proc::ask(r, "app", &dir.0, Duration::ZERO, "x");
        assert!(got.starts_with("error "), "{r:?}: {got}");
    }
}

/// Neither side takes something that is no file for the lock file.
#[cfg(unix)]
#[test]
fn a_pipe_is_no_lock_file() {
    let dir = Dir::new();
    let path = dir.0.join(APP_LOCK);
    let made = Command::new("mkfifo").arg(&path).status().expect("mkfifo");
    assert!(made.success());
    for &r in RUNTIMES.iter() {
        let (_p, got) = Proc::ask(r, "app", &dir.0, Duration::ZERO, "x");
        assert!(got.starts_with("error "), "{r:?}: {got}");
    }
}

/// A holder that ends deletes only the address it wrote itself. Windows does not let the folder of an open file go.
#[cfg(unix)]
#[test]
fn an_old_holder_leaves_the_address_of_a_new_folder() {
    for &r in RUNTIMES.iter() {
        let top = Dir::new();
        let dir = top.0.join("data");
        std::fs::create_dir(&dir).expect("mkdir");
        let (mut old, got) = Proc::ask(r, "app", &dir, LONG, "old");
        assert_eq!(got, "primary");
        std::fs::rename(&dir, top.0.join("moved")).expect("rename");
        std::fs::create_dir(&dir).expect("mkdir");
        let (new, got) = Proc::ask(r, "app", &dir, LONG, "new");
        assert_eq!(got, "primary");
        old.say("release");
        assert_eq!(old.hear(), "released");
        let (_third, got) = Proc::ask(r, "app", &dir, SHORT, "third");
        assert_eq!(got, "handed-over", "{r:?}");
        assert_eq!(new.hear(), "second third", "{r:?}");
    }
}

/// Something that is no small file in place of the address does not make a start wait.
#[cfg(unix)]
#[test]
fn a_pipe_or_a_huge_file_is_no_address() {
    let dir = Dir::new();
    let _lock = FileLock::try_acquire(&dir.0.join(APP_LOCK))
        .expect("lock")
        .expect("free");
    let stranger = TcpListener::bind("127.0.0.1:0").expect("bind");
    stranger.set_nonblocking(true).expect("nonblocking");
    let port = stranger.local_addr().expect("addr").port();
    let path = dir.0.join(APP_ENDPOINT);
    let pad = " ".repeat(4096);
    let huge = format!(r#"{{"v":1,"port":{port},"hello":"h","key":"k"}}{pad}"#);
    std::fs::write(&path, huge).expect("write");
    for pipe in [false, true] {
        if pipe {
            std::fs::remove_file(&path).expect("remove");
            let made = Command::new("mkfifo").arg(&path).status().expect("mkfifo");
            assert!(made.success());
        }
        for &r in RUNTIMES.iter() {
            let (_p, got) = Proc::ask(r, "app", &dir.0, SHORT, "x");
            assert_eq!(got, "held", "{r:?}, pipe: {pipe}");
        }
    }
    assert!(stranger.accept().is_err(), "nobody used the huge file");
}

#[cfg(unix)]
#[test]
fn the_files_are_owner_only_and_the_lock_file_stays_empty() {
    use std::os::unix::fs::PermissionsExt;
    for &r in RUNTIMES.iter() {
        let dir = Dir::new();
        let (_first, got) = Proc::ask(r, "app", &dir.0, LONG, "first");
        assert_eq!(got, "primary");
        for file in [APP_LOCK, APP_ENDPOINT] {
            let m = std::fs::metadata(dir.0.join(file)).expect("stat");
            assert_eq!(m.permissions().mode() & 0o777, 0o600, "{r:?} {file}");
            assert_eq!(m.len() == 0, file == APP_LOCK, "{r:?} {file}");
        }
    }
}

/// Why this side does not use `File::try_lock` on Windows: that locks the whole file, and `SQLite` must read it. The
/// log says what each runtime makes of it; it must not be a won lock.
#[cfg(windows)]
#[test]
fn a_lock_on_the_whole_file_is_never_won_by_the_other_side() {
    for &r in &RUNTIMES[1..] {
        let dir = Dir::new();
        std::fs::create_dir(dir.0.join("locks")).expect("mkdir");
        let file = std::fs::File::create(dir.0.join("locks/x.lock")).expect("create");
        file.try_lock().expect("free");
        let start = Instant::now();
        let (_p, got) = Proc::ask(r, "group", &dir.0, Duration::ZERO, "x");
        let took = start.elapsed();
        note(&format!(
            "whole file locked, {r:?} says {got:?} after {took:?}"
        ));
        assert_ne!(got, "primary", "{r:?}");
    }
}

/// A caller without the key is not heard, and silent ones do not block the next launch.
#[test]
fn the_holder_only_takes_arguments_with_the_key() {
    for &r in RUNTIMES.iter() {
        let dir = Dir::new();
        let (first, got) = Proc::ask(r, "app", &dir.0, LONG, "first");
        assert_eq!(got, "primary");
        let (addr, _) = address(&dir.0);
        let mut forged = TcpStream::connect(&addr).expect("connect");
        let line = format!("{}\n{{\"argv\":[\"forged\"]}}\n", "0".repeat(64));
        forged.write_all(line.as_bytes()).expect("send");
        // More than are answered side by side.
        let _silent: Vec<_> = (0..40)
            .map(|_| TcpStream::connect(&addr).expect("connect"))
            .collect();
        let (_second, got) = Proc::ask(Runtime::Rust, "app", &dir.0, LONG, "real");
        assert_eq!(got, "handed-over", "{r:?}");
        assert_eq!(first.hear(), "second real", "{r:?}");
    }
}

/// Many starts at once wait for a callback that takes its time. Each is heard once and gets its answer.
#[test]
fn many_starts_at_once_are_each_heard_once() {
    for &r in RUNTIMES.iter() {
        let dir = Dir::new();
        let (mut first, got) = Proc::ask(r, "app", &dir.0, LONG, "first");
        assert_eq!(got, "primary");
        first.say("slow");
        assert_eq!(first.hear(), "slow");
        let callers: Vec<_> = (0..40)
            .map(|n| {
                let dir = dir.0.clone();
                std::thread::spawn(move || app_lock(&dir, &[format!("{n:02}")], LONG, |_| true))
            })
            .collect();
        for (n, c) in callers.into_iter().enumerate() {
            let got = c.join().expect("caller").expect("caller");
            assert!(matches!(got, AppLock::HandedOver), "{r:?}, {n}: {got:?}");
        }
        // Whatever was heard comes before the answer to this.
        first.say("take");
        let mut heard: Vec<_> = std::iter::from_fn(|| Some(first.hear()))
            .take_while(|l| l != "take")
            .collect();
        heard.sort();
        let all: Vec<_> = (0..40).map(|n| format!("second {n:02}")).collect();
        assert_eq!(heard, all, "{r:?}");
    }
}

/// `Debug` output ends up in logs, which more people can read than the address file.
#[test]
fn debug_output_has_no_token() {
    let dir = Dir::new();
    let got = app_lock(&dir.0, &[], LONG, |_| true).expect("first");
    let text = std::fs::read_to_string(dir.0.join(APP_ENDPOINT)).expect("endpoint");
    let to: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    let AppLock::Primary(guard) = &got else {
        panic!("{got:?}")
    };
    let shown = format!("{got:?} {got:#?} {guard:?} {guard:#?}");
    assert!(shown.contains(APP_ENDPOINT), "{shown}");
    for token in ["hello", "key"] {
        let token = to[token].as_str().expect("token");
        assert!(!shown.contains(token), "{shown}");
    }
}

/// A holder that was killed while it wrote its address leaves a temporary file. The next one deletes it, and nothing else.
#[test]
fn the_next_holder_deletes_old_temporary_addresses() {
    for &r in RUNTIMES.iter() {
        let dir = Dir::new();
        let old = ["1.tmp", "1.0123abcd.tmp"].map(|e| format!("{APP_ENDPOINT}.{e}"));
        let kept = ["lucid-app.other.1.tmp", "lucid-app.endpoint.txt"];
        for name in old.iter().map(String::as_str).chain(kept) {
            std::fs::write(dir.0.join(name), "x").expect("write");
        }
        let (_first, got) = Proc::ask(r, "app", &dir.0, LONG, "first");
        assert_eq!(got, "primary");
        for name in old {
            assert!(!dir.0.join(&name).exists(), "{r:?} left {name}");
        }
        for name in kept {
            assert!(dir.0.join(name).exists(), "{r:?} deleted {name}");
        }
    }
}

#[test]
fn a_group_has_one_writer_and_groups_do_not_block_each_other() {
    for (a, b) in pairs() {
        let dir = Dir::new();
        let (mut first, got) = Proc::ask(a, "group", &dir.0, LONG, "run-state");
        assert_eq!(got, "primary");
        let (_other, got) = Proc::ask(b, "group", &dir.0, Duration::ZERO, "logs");
        assert_eq!(got, "primary", "{b:?}: another group is free");
        let (mut second, got) = Proc::ask(b, "group", &dir.0, SHORT, "run-state");
        assert_eq!(got, "held", "{b:?} while {a:?} writes");
        first.say("release");
        assert_eq!(first.hear(), "released");
        second.say("go");
        assert_eq!(second.hear(), "primary", "{b:?} after {a:?} released");
        second.kill();
        first.say("go");
        assert_eq!(first.hear(), "primary", "{a:?} after {b:?} was killed");
    }
}

/// What `isHeld` of `desktop/common_lock.ts` says about a group, under Bun or Node.
fn is_held(runtime: Runtime, dir: &Path, group: &str) -> bool {
    const SCRIPT: &str = "const { pathToFileURL } = await import('node:url'); \
        const { isHeld } = await import(pathToFileURL(process.env.MODULE).href); \
        console.log(await isHeld(process.env.DIR, process.env.GROUP, 0));";
    let mut c = if runtime == Runtime::Bun {
        Command::new("bun")
    } else {
        let mut c = Command::new("node");
        c.arg("--input-type=module").stderr(Stdio::null()); // its "SQLite is experimental" warning
        c
    };
    let module = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../desktop/common_lock.ts");
    let out = c
        .args(["-e", SCRIPT])
        .env("MODULE", module)
        .env("DIR", dir)
        .env("GROUP", group)
        .output()
        .expect("runs");
    match String::from_utf8_lossy(&out.stdout).trim() {
        "true" => true,
        "false" => false,
        said => panic!("{runtime:?}: {} {said:?}", out.status),
    }
}

/// Whoever wants the group alone, on either side, hears `want`: "held", or "primary" for one who gets it.
fn alone(dir: &Path, want: &str, when: &str) {
    for &r in RUNTIMES.iter() {
        let (_p, got) = Proc::ask(r, "group", dir, Duration::ZERO, "usage");
        assert_eq!(got, want, "{r:?} {when}");
    }
    for &r in &RUNTIMES[1..] {
        assert_eq!(is_held(r, dir, "usage"), want == "held", "{r:?} {when}");
    }
}

/// Two processes share a group, and nobody gets it alone until both are gone, however they go.
#[test]
fn a_shared_group_is_held_until_its_last_holder_is_gone() {
    let dir = Dir::new();
    let share = || Proc::ask(Runtime::Rust, "shared", &dir.0, Duration::ZERO, "usage");
    let (mut first, got) = share();
    assert_eq!(got, "primary");
    let (second, got) = share();
    assert_eq!(got, "joined", "beside the first");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let file = std::fs::metadata(dir.0.join("locks/usage.lock")).expect("there");
        assert_eq!(file.permissions().mode() & 0o777, 0, "shut while held");
    }
    alone(&dir.0, "held", "while both share it");
    first.say("release");
    assert_eq!(first.hear(), "released");
    alone(&dir.0, "held", "while the second shares it");
    first.say("go");
    assert_eq!(first.hear(), "joined", "beside the second");
    second.kill();
    alone(&dir.0, "held", "after the second was killed");
    first.kill();
    alone(&dir.0, "primary", "after both were killed");
    let (_next, got) = share();
    assert_eq!(got, "primary", "what was killed leaves nothing");
}

#[test]
fn a_group_somebody_holds_alone_is_not_shared() {
    for &r in RUNTIMES.iter() {
        let dir = Dir::new();
        let (mut holder, got) = Proc::ask(r, "group", &dir.0, LONG, "usage");
        assert_eq!(got, "primary");
        let (mut sharer, got) = Proc::ask(Runtime::Rust, "shared", &dir.0, SHORT, "usage");
        assert_eq!(got, "held", "{r:?}");
        holder.say("release");
        assert_eq!(holder.hear(), "released");
        sharer.say("go");
        assert_eq!(sharer.hear(), "primary", "{r:?}");
    }
}

/// A try of `desktop/common_lock.ts` holds `SQLite`'s shared lock on the way to the one it wants, which a sharer does
/// not take for another sharer.
#[test]
fn a_typescript_reader_is_not_taken_for_a_sharer() {
    // The lock that stays: a transaction that has read. The database stays referred to until the end: garbage
    // collection closes one that is not, and the lock with it.
    const SCRIPT: &str = "const bun = !!process.versions.bun; \
        const m = await import(bun ? 'bun:sqlite' : 'node:sqlite'); \
        const db = new (bun ? m.Database : m.DatabaseSync)(process.env.FILE); \
        db.exec('BEGIN; SELECT count(*) FROM sqlite_schema'); \
        console.log('reading'); \
        process.stdin.once('data', () => { db.close(); process.exit(0); });";
    for &r in &RUNTIMES[1..] {
        let dir = Dir::new();
        std::fs::create_dir(dir.0.join("locks")).expect("mkdir");
        let mut c = if r == Runtime::Bun {
            Command::new("bun")
        } else {
            let mut c = Command::new("node");
            c.arg("--input-type=module").stderr(Stdio::null());
            c
        };
        let mut reader = c
            .args(["-e", SCRIPT])
            .env("FILE", dir.0.join("locks/usage.lock"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("runs");
        let mut said = String::new();
        BufReader::new(reader.stdout.take().expect("piped"))
            .read_line(&mut said)
            .expect("a line");
        assert_eq!(said.trim(), "reading", "{r:?}");
        let (_p, got) = Proc::ask(Runtime::Rust, "group", &dir.0, Duration::ZERO, "usage");
        assert_eq!(got, "held", "{r:?} holds a lock");
        let (_p, got) = Proc::ask(Runtime::Rust, "shared", &dir.0, Duration::ZERO, "usage");
        assert_eq!(got, "primary", "{r:?} is no sharer");
        reader.kill().expect("our own child");
        reader.wait().expect("reaped");
    }
}

/// A refused try of the process that shares a group does not let go of it.
#[test]
fn trying_for_a_shared_group_alone_does_not_lose_it() {
    let dir = Dir::new();
    let shared = group_lock_shared(&dir.0, "usage", Duration::ZERO)
        .expect("lock")
        .expect("free");
    let again = group_lock(&dir.0, "usage", Duration::ZERO).expect("second");
    assert!(again.is_none(), "{again:?}");
    // A `fcntl` lock belongs to the process, which holds each file once.
    #[cfg(unix)]
    {
        let again = group_lock_shared(&dir.0, "usage", Duration::ZERO).expect("third");
        assert!(again.is_none(), "{again:?}");
    }
    alone(&dir.0, "held", "after our own tries");
    drop(shared);
    alone(&dir.0, "primary", "after it was dropped");
}

/// Sharers and those who want the group alone try at once: each is answered, none with an error.
#[test]
fn tries_to_share_and_to_hold_alone_are_never_an_error() {
    let dir = Dir::new();
    let run = Duration::from_secs(2);
    let mut all = [
        (Runtime::Rust, "shares"),
        (Runtime::Rust, "shares"),
        (Runtime::Rust, "tries"),
        (Runtime::Bun, "tries"),
    ]
    .map(|(r, mode)| Proc::new(r, mode, &dir.0, run, "usage"));
    for p in &mut all {
        p.say("go");
    }
    for p in all {
        let said = p.hear();
        assert!(said.ends_with(" []"), "{said}");
    }
}

/// `fcntl` locks belong to the process, so this side has to keep count itself.
#[test]
fn one_process_cannot_take_a_lock_twice_or_lose_it_by_trying() {
    let dir = Dir::new();
    let path = dir.0.join("x.lock");
    let lock = FileLock::try_acquire(&path).expect("lock").expect("free");
    assert!(FileLock::try_acquire(&path).expect("second").is_none());
    // Through another name for the same folder too.
    #[cfg(unix)]
    {
        let alias = dir.0.join("alias");
        std::os::unix::fs::symlink(&dir.0, &alias).expect("symlink");
        let second = FileLock::try_acquire(&alias.join("x.lock")).expect("alias");
        assert!(second.is_none());
    }
    std::fs::create_dir(dir.0.join("locks")).expect("mkdir");
    drop(lock);
    let lock = FileLock::try_acquire(&path).expect("lock").expect("free");
    // Another process still finds it held after our refused tries.
    std::fs::hard_link(&path, dir.0.join("locks/x.lock")).expect("link");
    for &r in RUNTIMES.iter() {
        let (_p, got) = Proc::ask(r, "group", &dir.0, Duration::ZERO, "x");
        assert_eq!(got, "held", "{r:?}");
    }
    drop(lock);
}

/// On Linux and macOS the file of a group opens only for its lock, in each runtime's way to take it.
#[cfg(unix)]
#[test]
fn a_group_file_has_no_rights_while_it_is_held() {
    use std::os::unix::fs::PermissionsExt as _;
    for (a, b) in pairs() {
        let dir = Dir::new();
        let (first, answer) = Proc::ask(a, "group", &dir.0, Duration::ZERO, "usage");
        assert_eq!(answer, "primary", "{a:?}");
        let mode = || {
            let file = std::fs::metadata(dir.0.join("locks/usage.lock")).expect("there");
            file.permissions().mode() & 0o777
        };
        assert_eq!(mode(), 0, "{a:?}");
        let (second, answer) = Proc::ask(b, "group", &dir.0, Duration::ZERO, "usage");
        assert_eq!(answer, "held", "{a:?} {b:?}");
        assert_eq!(mode(), 0, "{a:?} {b:?}");
        drop(second);
        first.kill();
        let (_third, answer) = Proc::ask(b, "group", &dir.0, Duration::from_secs(5), "usage");
        assert_eq!(
            answer, "primary",
            "{a:?} {b:?}: free after the holder's end"
        );
    }
}

/// Whoever tries a lock at the same time as others gets it or is told that it is taken.
#[test]
fn many_tries_at_once_are_never_an_error() {
    for n in [2, 3, 8] {
        let dir = Dir::new();
        let run = Duration::from_secs(2);
        let mut all: Vec<_> = (0..n)
            .map(|i| Proc::new(RUNTIMES[i % RUNTIMES.len()], "tries", &dir.0, run, "usage"))
            .collect();
        for p in &mut all {
            p.say("go");
        }
        for p in all {
            assert_eq!(p.hear(), "true []", "{n} processes");
        }
    }
}

/// One error is not enough to give up, and one that stays is not hidden behind "held".
#[test]
fn an_error_that_stays_is_told() {
    let dir = Dir::new();
    std::fs::create_dir_all(dir.0.join("locks/usage.lock")).expect("a folder in its place");
    for &r in RUNTIMES.iter() {
        for wait in [Duration::ZERO, Duration::from_secs(20)] {
            let began = std::time::Instant::now();
            let (_p, answer) = Proc::ask(r, "group", &dir.0, wait, "usage");
            assert!(answer.starts_with("error "), "{r:?}: {answer}");
            assert!(began.elapsed() < Duration::from_secs(15), "{r:?}");
        }
    }
}

/// A refusal that is not shown to be crossed is told: here the file has mode 0400 before and after, and as it is
/// root's nobody else can change that.
#[cfg(target_os = "linux")]
#[test]
fn a_file_that_may_not_be_written_is_told() {
    const ROOTS: &str = "/proc/1/environ";
    if std::fs::OpenOptions::new().write(true).open(ROOTS).is_ok() {
        note("skipped: this user can write to a file of root's");
        return;
    }
    let dir = Dir::new();
    std::fs::create_dir(dir.0.join("locks")).expect("mkdir");
    std::os::unix::fs::symlink(ROOTS, dir.0.join("locks/usage.lock")).expect("link");
    for &r in RUNTIMES.iter() {
        for wait in [Duration::ZERO, Duration::from_secs(20)] {
            let began = Instant::now();
            let (_p, answer) = Proc::ask(r, "group", &dir.0, wait, "usage");
            assert!(answer.starts_with("error "), "{r:?}: {answer}");
            assert!(began.elapsed() < Duration::from_secs(15), "{r:?}");
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_released_lock_is_free_while_other_threads_start_programs() {
    let dir = Dir::new();
    let done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    let mut c = Command::new("/bin/true");
                    // SAFETY: only sleeps, which is async-signal-safe.
                    unsafe {
                        std::os::unix::process::CommandExt::pre_exec(&mut c, || {
                            std::thread::sleep(Duration::from_millis(5));
                            Ok(())
                        });
                    }
                    let _ = c.status();
                }
            });
        }
        let mut free = 0;
        for _ in 0..200 {
            let held = FileLock::try_acquire(&dir.0.join("a.lock")).expect("a lock file");
            free += u32::from(held.is_some());
            std::thread::sleep(Duration::from_millis(1));
        }
        done.store(true, Ordering::Relaxed);
        assert_eq!(free, 200);
    });
}

#[test]
fn bad_input_is_an_error() {
    let dir = Dir::new();
    for group in ["", "../x", "A", "a/b", &"a".repeat(65)] {
        assert!(
            group_lock(&dir.0, group, Duration::ZERO).is_err(),
            "{group:?}"
        );
    }
    let long = ["x".repeat(64 * 1024)];
    // Only a problem when there is somebody to hand them to.
    let first = app_lock(&dir.0, &long, Duration::ZERO, |_| true).expect("first");
    assert!(matches!(first, AppLock::Primary(_)), "{first:?}");
    let e = app_lock(&dir.0, &long, Duration::ZERO, |_| true).expect_err("second");
    assert_eq!(e.to_string(), "arguments too long to hand over");
    // A data folder that is a file.
    let file = dir.0.join("file");
    std::fs::write(&file, "").expect("write");
    assert!(app_lock(&file, &[], Duration::ZERO, |_| true).is_err());
}

/// A folder this user may not write to is an error, never a won lock.
#[cfg(unix)]
#[test]
fn a_foreign_folder_is_an_error() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Dir::new();
    let set = |mode| {
        std::fs::set_permissions(&dir.0, std::fs::Permissions::from_mode(mode)).expect("chmod");
    };
    set(0o500);
    let got = app_lock(&dir.0, &[], Duration::ZERO, |_| true);
    set(0o700);
    // Root ignores the mode; nothing to check there.
    if !dir.0.join(APP_LOCK).exists() {
        assert!(got.is_err(), "{got:?}");
    }
}

/// `group_lock_no_link` takes the lock in a plain folder and opens nothing behind a link.
#[cfg(unix)]
#[test]
fn a_lock_path_that_is_a_link_is_not_followed() {
    use lucid_base::common_lock::group_lock_no_link;
    use std::os::unix::fs::symlink;
    let dir = Dir::new();
    let locks = dir.0.join("locks");
    let target = dir.0.join("target");
    std::fs::create_dir(&target).expect("folder");
    let refused = || {
        let e = group_lock_no_link(&dir.0, "x", Duration::ZERO).expect_err("a link");
        assert_eq!(e.to_string(), "the lock path is a link");
        assert_eq!(std::fs::read_dir(&target).expect("list").count(), 0);
    };
    symlink(&target, &locks).expect("link");
    refused();
    std::fs::remove_file(&locks).expect("removed");
    std::fs::create_dir(&locks).expect("folder");
    symlink(target.join("made"), locks.join("x.lock")).expect("link");
    refused();
    std::fs::remove_file(locks.join("x.lock")).expect("removed");
    let lock = group_lock_no_link(&dir.0, "x", Duration::ZERO).expect("lock");
    assert!(lock.is_some(), "free");
}

/// Waiting ends at the limit even when the lock never comes free.
#[test]
fn waiting_has_an_end() {
    let dir = Dir::new();
    let _lock = group_lock(&dir.0, "x", Duration::ZERO)
        .expect("lock")
        .expect("free");
    let start = Instant::now();
    let again = group_lock(&dir.0, "x", SHORT).expect("second");
    assert!(again.is_none() && start.elapsed() >= SHORT);
}
