// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The three programs as they run at a user's: the app's supervisor (`lucid-shell`), the front door it starts, and the
//! engine that one starts. Each of them ends in every way there is, and no process is left over, no request arrives
//! twice, and the next start works.
//!
//! `LUCID_ROUNDS=100` repeats each test. `LUCID_REAL_ENGINE=1` takes `desktop/dev.ts` in place of the stand-in (it needs
//! `bun install` in the root and in `desktop/`); the tests that count requests keep the stand-in. Run many rounds in a
//! network of their own: `unshare -rn sh -c 'ip link set lo up && ...'`.

mod common;

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use common::{ENGINE, Folder, free_port, is_free, repo};
use lucid_base::leftover_reaper::{
    ProcRow, ProcessOps as _, Signal, SystemProcesses, may_be_same, strict_descendants,
};
use lucid_shell::engine::front_door::{self, EXIT_PORT_BUSY, put_in_front};
use lucid_shell::engine::launch::{EnvKeys, EnvPlan, SpawnPlan};
use lucid_shell::engine::launch_keys::{Nonce, Token};
use lucid_shell::engine::supervisor::{
    EngineTarget, LoopbackNet, QUIT_BUDGET, RestartReason, START_BUDGET, ServerWait, StdSpawner,
    Supervisor,
};

type Sup = Supervisor<StdSpawner, LoopbackNet, SystemProcesses>;

const PLATFORM: &str = if cfg!(windows) {
    "win32"
} else if cfg!(target_os = "macos") {
    "darwin"
} else {
    "linux"
};
/// Far longer than anything here takes.
const HANG: Duration = Duration::from_secs(60);

fn rounds() -> usize {
    let given = std::env::var("LUCID_ROUNDS").ok();
    given.map_or(1, |n| n.parse().expect("a number"))
}

/// Which engine a test takes.
#[derive(Clone, Copy, PartialEq)]
enum Engine {
    /// The stand-in, which counts requests.
    Counting,
    /// The real one, when that is asked for.
    Any,
}

impl Engine {
    fn is_real(self) -> bool {
        self == Self::Any && std::env::var("LUCID_REAL_ENGINE").is_ok_and(|v| v == "1")
    }
}

/// The app's part in this process, with its engine started and not waited for.
struct App {
    sup: Sup,
    port: u16,
}

impl App {
    fn start(data: &Path, port: u16, engine: Engine) -> Self {
        let mut env = EnvPlan::new(EnvKeys::for_platform(PLATFORM));
        for (name, value) in std::env::vars() {
            let foreign = ["LUCID_", "PI_", "OMP_", "FAKE_"];
            if !foreign
                .iter()
                .any(|p| name.to_ascii_uppercase().starts_with(p))
            {
                env.set(name, value);
            }
        }
        let nonce = Nonce::generate().expect("random bytes");
        let home = data.join("home");
        std::fs::create_dir_all(home.join(".omp")).expect("a folder");
        let text = |p: &Path| p.to_str().expect("UTF-8").to_owned();
        for (name, value) in [
            ("HOME", text(&home)),
            ("USERPROFILE", text(&home)),
            ("LUCID_GUI_SETTINGS_FILE", text(&home.join("gui.json"))),
            ("LUCID_JOB_OS_TASKS", "0".to_owned()),
            ("LUCID_DATA_ROOT", text(data)),
            ("LUCID_ENGINE_NONCE", nonce.expose().to_owned()),
            ("LUCID_MAIN_PID", std::process::id().to_string()),
            ("PORT", port.to_string()),
        ] {
            env.set(name, value);
        }
        let desktop = repo().join("desktop");
        let (args, cwd) = if engine.is_real() {
            (vec!["run".to_owned(), "desktop/dev.ts".to_owned()], repo())
        } else {
            let args = ["-e".to_owned(), ENGINE.to_owned(), text(&desktop)];
            (args.into(), data.to_owned())
        };
        let direct = SpawnPlan {
            program: "bun".into(),
            args,
            cwd,
            env,
            compiled: false,
            line: None,
        };
        let token = || Token::generate().expect("random bytes");
        let door = env!("CARGO_BIN_EXE_lucid-engine-rs").into();
        let mut sup = Supervisor::new(
            StdSpawner::default(),
            LoopbackNet,
            SystemProcesses::new(PLATFORM),
            EngineTarget {
                plan: put_in_front(door, direct, port, &token(), &token()),
                port,
                nonce,
                platform: PLATFORM.to_owned(),
                self_pid: std::process::id(),
                ending: Arc::default(),
            },
        );
        sup.start(START_BUDGET, &mut |_| {});
        Self { sup, port }
    }

    fn up(data: &Path, port: u16, engine: Engine) -> Self {
        let mut app = Self::start(data, port, engine);
        app.wait();
        app
    }

    fn wait(&mut self) {
        let up = self.sup.wait_for_server(Some(HANG));
        assert_eq!(up, ServerWait::Ready, "{}", self.sup.tail());
    }

    fn door(&self) -> u32 {
        self.sup.pid().expect("it was started")
    }

    /// The front door, the engine, and what these have started.
    fn programs(&self) -> Programs {
        Programs::under(self.door())
    }

    fn quit(mut self) {
        let report = self.sup.end_run(QUIT_BUDGET);
        assert!(report.verified, "{report:?}\n{}", self.sup.tail());
        assert!(is_free(self.port), "the port is free again");
    }
}

fn table() -> Vec<ProcRow> {
    let mut procs = SystemProcesses::new(PLATFORM);
    procs
        .list(None, Duration::from_secs(20))
        .expect("the process list")
}

/// Processes as they were at one moment, the front door first and the engine second. On Windows each also has a console
/// that nobody sees, a process of its own.
struct Programs(Vec<ProcRow>);

impl Programs {
    fn under(door: u32) -> Self {
        let rows = table();
        let door = rows.iter().find(|r| r.pid == door).expect("it runs");
        let mut all = vec![door.clone()];
        all.extend(
            strict_descendants(&rows, door, PLATFORM)
                .into_iter()
                .cloned(),
        );
        let is_engine = |r: &ProcRow| r.ppid == door.pid && r.name != "conhost.exe";
        let Some(engine) = all.iter().position(is_engine) else {
            panic!("the engine runs: {all:?}");
        };
        all.swap(1, engine);
        assert_eq!(all[1].ppid, door.pid, "started by the front door");
        Self(all)
    }

    fn door(&self) -> &ProcRow {
        &self.0[0]
    }

    fn engine(&self) -> &ProcRow {
        &self.0[1]
    }

    /// None of them runs any more. Gives how long that took.
    fn are_gone(&self) -> Duration {
        let began = Instant::now();
        loop {
            let rows = table();
            let left: Vec<_> = self
                .0
                .iter()
                .filter(|was| {
                    let now = rows.iter().find(|r| r.pid == was.pid);
                    now.is_some_and(|now| may_be_same(was, now))
                })
                .collect();
            if left.is_empty() {
                return began.elapsed();
            }
            assert!(began.elapsed() < HANG, "left over: {left:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Ends exactly this process, hard.
fn kill(row: &ProcRow) {
    SystemProcesses::new(PLATFORM).signal(row, Signal::Kill);
}

/// Nothing of a start is in the data folder that would only be there while it runs. Windows has no way to ask a program to
/// end, so there the files stay until the next start.
fn is_tidy(data: &Path) {
    if cfg!(windows) {
        return;
    }
    let sockets = std::fs::read_dir(data.join("engine-socket"));
    let left: Vec<_> = sockets.into_iter().flatten().flatten().collect();
    assert!(left.is_empty(), "{left:?}");
    assert!(
        !data.join("lucid-front-door.json").exists(),
        "the note is gone"
    );
}

/// One request on a connection of its own: the status, or `None` without a whole answer.
fn ask(port: u16, target: &str) -> Option<u16> {
    let mut stream = TcpStream::connect(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).ok()?;
    stream.set_read_timeout(Some(HANG)).ok()?;
    let request = format!(
        "POST {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}"
    );
    stream.write_all(request.as_bytes()).ok()?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).ok()?;
    let (head, body) = answer.split_once("\r\n\r\n")?;
    let whole = !body.is_empty();
    whole
        .then(|| head.split(' ').nth(1)?.parse().ok())
        .flatten()
}

/// Each request of a client by its own name, and the status of its answer.
type Asked = Vec<(String, Option<u16>)>;

/// Clients that ask without a pause until they are stopped.
struct Clients {
    stop: Arc<AtomicBool>,
    asking: Vec<std::thread::JoinHandle<Asked>>,
}

impl Clients {
    fn start(port: u16) -> Self {
        let stop = Arc::<AtomicBool>::default();
        let client = |c: usize| {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let mut asked = Vec::new();
                while !stop.load(Ordering::SeqCst) {
                    let id = format!("?id={c}-{}", asked.len());
                    let status = ask(port, &format!("/count{id}"));
                    asked.push((id, status));
                    std::thread::sleep(Duration::from_millis(5));
                }
                asked
            })
        };
        let asking = (0..4).map(client).collect();
        Self { stop, asking }
    }

    /// Stops them. No request may have arrived twice, and one that was answered has arrived.
    fn arrived_once(self, data: &Path) {
        self.stop.store(true, Ordering::SeqCst);
        let mut seen = HashMap::<String, usize>::new();
        let asked = self
            .asking
            .into_iter()
            .flat_map(|c| c.join().expect("a client"));
        let asked: Asked = asked.collect();
        let arrived = std::fs::read_to_string(data.join("arrived")).expect("some arrived");
        for id in arrived.lines() {
            *seen.entry(id.to_owned()).or_default() += 1;
        }
        let twice: Vec<_> = seen.iter().filter(|(_, n)| **n > 1).collect();
        assert!(twice.is_empty(), "{twice:?}");
        let mut answered = 0;
        for (id, status) in asked {
            match status {
                Some(200) => {
                    answered += 1;
                    assert!(seen.contains_key(&id), "{id}");
                }
                // It says so itself when a request may have arrived; with 503 it has not.
                Some(503) => assert!(!seen.contains_key(&id), "{id}"),
                Some(502) | None => {}
                Some(other) => panic!("{id}: {other}"),
            }
        }
        assert!(answered > 0, "some were answered");
    }
}

#[test]
fn a_start_and_a_quit_leave_nothing() {
    let (data, port) = (Folder::new(), free_port());
    for _ in 0..rounds() {
        let app = App::up(&data.0, port, Engine::Any);
        let programs = app.programs();
        let discovery = data.0.join(format!("engine-discovery-{port}.json"));
        if Engine::Any.is_real() {
            let found = std::fs::read_to_string(&discovery).expect("for other programs");
            let found: serde_json::Value = serde_json::from_str(&found).expect("JSON");
            assert_eq!(found["port"], port, "the port that others can reach");
            assert_eq!(found["pid"], programs.engine().pid);
        }
        app.quit();
        programs.are_gone();
        is_tidy(&data.0);
        assert!(cfg!(windows) || !discovery.exists());
    }
}

/// The front door starts the next one, and the app's window is told.
#[test]
fn a_crashed_engine_comes_back() {
    let (data, port) = (Folder::new(), free_port());
    let mut app = App::up(&data.0, port, Engine::Counting);
    let clients = Clients::start(port);
    for _ in 0..rounds() {
        let before = app.programs();
        assert!(!front_door::engine_is_down(&app.sup.tail()));
        kill(before.engine());
        let began = Instant::now();
        while !front_door::engine_is_down(&app.sup.tail()) {
            assert!(began.elapsed() < HANG, "{}", app.sup.tail());
            std::thread::sleep(Duration::from_millis(5));
        }
        while front_door::engine_is_down(&app.sup.tail()) {
            assert!(began.elapsed() < HANG, "{}", app.sup.tail());
            std::thread::sleep(Duration::from_millis(5));
        }
        app.wait();
        let after = app.programs();
        assert_eq!(after.door().pid, before.door().pid, "the same front door");
        assert_ne!(after.engine().pid, before.engine().pid);
        assert_eq!(app.sup.exit(), None);
    }
    clients.arrived_once(&data.0);
    let programs = app.programs();
    app.quit();
    programs.are_gone();
    is_tidy(&data.0);
}

/// The engine ends with it, the app sees its end, and a restart from the window works.
#[test]
fn a_crashed_front_door_takes_the_engine_along() {
    for _ in 0..rounds() {
        let (data, port) = (Folder::new(), free_port());
        let mut app = App::up(&data.0, port, Engine::Counting);
        let clients = Clients::start(port);
        let before = app.programs();
        std::thread::sleep(Duration::from_millis(30));
        kill(before.door());
        let began = Instant::now();
        while app.sup.exit().is_none() {
            assert!(began.elapsed() < HANG, "its end is seen");
            std::thread::sleep(Duration::from_millis(5));
        }
        let restart = app.sup.restart("requested from the window", &mut |_| {});
        assert_eq!(
            restart.reason,
            RestartReason::Restarted,
            "{}",
            app.sup.tail()
        );
        before.are_gone();
        clients.arrived_once(&data.0);
        let after = app.programs();
        app.quit();
        after.are_gone();
        is_tidy(&data.0);
    }
}

/// The app's part of the next test, in a process of its own.
#[test]
#[ignore = "started by the_programs_of_a_killed_app_end"]
fn app_that_gets_killed() {
    let Ok(data) = std::env::var("APP_DATA") else {
        return;
    };
    let port = std::env::var("APP_PORT").expect("a port");
    let app = App::up(Path::new(&data), port.parse().expect("a port"), Engine::Any);
    println!("\nup {}", app.door());
    std::thread::sleep(HANG);
}

#[test]
fn the_programs_of_a_killed_app_end() {
    let (data, port) = (Folder::new(), free_port());
    let mut longest = Duration::ZERO;
    for _ in 0..rounds() {
        let mut app = std::process::Command::new(std::env::current_exe().expect("a path"))
            .args([
                "--exact",
                "app_that_gets_killed",
                "--ignored",
                "--nocapture",
            ])
            .env("APP_DATA", &data.0)
            .env("APP_PORT", port.to_string())
            .stdout(Stdio::piped())
            .spawn()
            .expect("it starts");
        let out = BufReader::new(app.stdout.take().expect("piped"));
        let door = out.lines().map_while(Result::ok).find_map(|line| {
            let pid = line.strip_prefix("up ")?;
            pid.parse().ok()
        });
        let programs = Programs::under(door.expect("it comes up"));
        app.kill().expect("it runs");
        app.wait().expect("it ends");
        longest = longest.max(programs.are_gone());
        // The next start, at once and on the same port.
        let next = App::up(&data.0, port, Engine::Any);
        let programs = next.programs();
        next.quit();
        programs.are_gone();
        is_tidy(&data.0);
    }
    println!("all ended within {longest:?}");
}

#[test]
fn a_taken_port_is_named_and_nothing_is_started() {
    for _ in 0..rounds() {
        let (data, port) = (Folder::new(), free_port());
        // Some other program.
        let mut other = std::process::Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"))
            .args(["--port", &port.to_string(), "--attach", "1"])
            .env_remove("LUCID_MAIN_PID")
            .env_remove("LUCID_ENGINE_HANDOFF")
            .spawn()
            .expect("it starts");
        let began = Instant::now();
        // Not `is_free`, which on Windows takes the port for a moment itself.
        while TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err() {
            assert!(began.elapsed() < HANG, "it listens");
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut app = App::start(&data.0, port, Engine::Any);
        let began = Instant::now();
        let exit = loop {
            if let Some(exit) = app.sup.exit() {
                break exit;
            }
            assert!(began.elapsed() < HANG, "it gives up");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(exit.code, Some(EXIT_PORT_BUSY));
        assert!(!data.0.join("last-pid").exists(), "no engine was started");
        other.kill().expect("it runs");
        other.wait().expect("it ends");
        App::up(&data.0, port, Engine::Any).quit();
    }
}

/// Two apps on one data folder: the second one's engine starts only once the first one's has ended.
#[test]
fn a_second_app_waits_for_the_first_one() {
    let (data, ports) = (Folder::new(), [free_port(), free_port()]);
    for round in 0..rounds() {
        let first = App::up(&data.0, ports[round % 2], Engine::Any);
        let programs = first.programs();
        let mut second = App::start(&data.0, ports[(round + 1) % 2], Engine::Any);
        let early = second.sup.wait_for_server(Some(Duration::from_millis(400)));
        assert_eq!(early, ServerWait::Down, "beside the first one");
        assert_eq!(second.sup.exit(), None, "it waits");
        let tail = second.sup.tail();
        assert!(
            tail.contains("another LUCID uses the data folder"),
            "{tail}"
        );
        assert!(first.port != second.port && ask(first.port, "/").is_some());
        first.quit();
        programs.are_gone();
        second.wait();
        second.quit();
        is_tidy(&data.0);
    }
}

/// The programs stand still for a moment, as in a computer that sleeps, all at once or one of them, and go on.
#[cfg(unix)]
#[test]
fn after_a_sleep_everything_goes_on() {
    use rustix::process::{Pid, Signal as Unix, kill_process};
    let (data, port) = (Folder::new(), free_port());
    let mut app = App::up(&data.0, port, Engine::Counting);
    let clients = Clients::start(port);
    let programs = app.programs();
    let both = [programs.door(), programs.engine()];
    let send = |row: &ProcRow, signal| {
        let pid = Pid::from_raw(row.pid.cast_signed()).expect("a number");
        kill_process(pid, signal).expect("it runs");
    };
    for round in 0..rounds() {
        // Both, or only one of them.
        let asleep: Vec<_> = both
            .iter()
            .enumerate()
            .filter(|(n, _)| round % 3 != n + 1)
            .map(|(_, row)| *row)
            .collect();
        for row in &asleep {
            send(row, Unix::STOP);
        }
        std::thread::sleep(Duration::from_millis(700));
        for row in &asleep {
            send(row, Unix::CONT);
        }
        app.wait();
    }
    clients.arrived_once(&data.0);
    let after = app.programs();
    assert_eq!(after.door().pid, both[0].pid, "nothing was started again");
    assert_eq!(after.engine().pid, both[1].pid, "nothing was started again");
    app.quit();
    after.are_gone();
}
