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
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use common::{ENGINE, Folder, free_port, is_free, repo};
use lucid_base::leftover_reaper::{
    ProcRow, ProcessOps as _, Signal, SystemProcesses, may_be_same, strict_descendants,
};
use lucid_models::engine_discovery::{discovery_dir, discovery_path};
use lucid_shell::engine::front_door::{EXIT_PORT_BUSY, put_in_front};
use lucid_shell::engine::launch::{EnvKeys, EnvPlan, SpawnPlan};
use lucid_shell::engine::launch_keys::{Nonce, Token};
use lucid_shell::engine::supervisor::{
    EngineTarget, LatestOutput, LoopbackNet, QUIT_BUDGET, RestartReason, START_BUDGET, ServerWait,
    StdSpawner, Supervisor,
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
    output: LatestOutput,
    port: u16,
    /// What the real engine wants to see before it starts its dictation server.
    token: Option<Token>,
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
        #[cfg(unix)]
        if engine.is_real() {
            env.set("LUCID_WHISPER_BIN", text(&dictation_server(data, &home)));
            // Both apps on one folder are told the same port, as those of one user are. Other tests have other folders.
            let folder = text(data);
            let (_, n) = folder.rsplit_once('-').expect("a number at its end");
            let port = 19_000 + n.parse::<u16>().expect("a small number");
            env.set("LUCID_WHISPER_PORT", port.to_string());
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
        let main = token();
        let door = env!("CARGO_BIN_EXE_lucid-engine-rs").into();
        let spawner = StdSpawner::default();
        let output = spawner.output.clone();
        let mut sup = Supervisor::new(
            spawner,
            LoopbackNet,
            SystemProcesses::new(),
            EngineTarget {
                plan: put_in_front(door, direct, port, &main, &token()),
                port,
                nonce,
                platform: PLATFORM.to_owned(),
                self_pid: std::process::id(),
                ending: Arc::default(),
            },
        );
        sup.start(START_BUDGET, &mut |_| {});
        Self {
            sup,
            output,
            port,
            token: (engine.is_real() && cfg!(unix)).then_some(main),
        }
    }

    fn up(data: &Path, port: u16, engine: Engine) -> Self {
        let mut app = Self::start(data, port, engine);
        app.wait();
        app.start_dictation();
        app
    }

    /// The real engine starts its dictation server when it is needed.
    fn start_dictation(&self) {
        if let Some(token) = &self.token {
            let header = format!("x-lucid-token: {}\r\n", token.expose());
            let status = ask_with(self.port, "/api/whisper/start", &header);
            assert_eq!(status, Some(200), "{}", self.sup.tail());
        }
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
    let mut procs = SystemProcesses::new();
    procs
        .list(None, Duration::from_secs(20))
        .expect("the process list")
}

/// Processes as they were at one moment, the front door first and the engine second. On Windows each also has a console
/// that nobody sees, a process of its own.
#[derive(Debug)]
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
    SystemProcesses::new().signal(row, Signal::Kill);
}

/// A stand-in for the dictation server.
#[cfg(unix)]
fn dictation_server(data: &Path, home: &Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    const SERVER: &str = r#"#!/bin/sh
exec bun -e '
const port = Number(process.argv[process.argv.indexOf("--port") + 1]);
Bun.serve({ hostname: "127.0.0.1", port, reusePort: true, fetch: () => Response.json({ status: "ok" }) });
' -- "$@"
"#;
    let model = home.join(".omp/whisper/ggml-tiny.en.bin");
    let program = data.join("whisper-server");
    if !program.exists() {
        std::fs::create_dir_all(model.parent().expect("a folder")).expect("a folder");
        std::fs::write(model, "").expect("written");
        // In one step: the other app may start it at this moment.
        let new = data.join(format!("whisper-server-{:?}", std::thread::current().id()));
        std::fs::write(&new, SERVER).expect("written");
        std::fs::set_permissions(&new, PermissionsExt::from_mode(0o755)).expect("it is ours");
        std::fs::rename(new, &program).expect("it is ours");
    }
    program
}

/// Nothing of a start is in the data folder that would only be there while it runs. Windows has no way to ask a program to
/// end, so there the files stay until the next start.
fn is_tidy(data: &Path, port: u16) {
    if cfg!(windows) {
        return;
    }
    let sockets = std::fs::read_dir(data.join(format!("engine-socket-{port}")));
    let left: Vec<_> = sockets.into_iter().flatten().flatten().collect();
    assert!(left.is_empty(), "{left:?}");
    assert!(
        !data.join(format!("lucid-front-door-{port}.json")).exists(),
        "the note is gone"
    );
}

/// One request on a connection of its own: the status, or `None` without a whole answer.
fn ask(port: u16, target: &str) -> Option<u16> {
    ask_with(port, target, "")
}

fn ask_with(port: u16, target: &str, header: &str) -> Option<u16> {
    let mut stream = TcpStream::connect(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).ok()?;
    stream.set_read_timeout(Some(HANG)).ok()?;
    let request = format!(
        "POST {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n{header}Content-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}"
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
    /// How many answers with 200 they have had.
    answered: Arc<AtomicUsize>,
    asking: Vec<std::thread::JoinHandle<Asked>>,
}

impl Clients {
    fn start(port: u16) -> Self {
        let stop = Arc::<AtomicBool>::default();
        let answered = Arc::<AtomicUsize>::default();
        let client = |c: usize| {
            let (stop, answered) = (Arc::clone(&stop), Arc::clone(&answered));
            std::thread::spawn(move || {
                let mut asked = Vec::new();
                while !stop.load(Ordering::SeqCst) {
                    let id = format!("?id={c}-{}", asked.len());
                    let status = ask(port, &format!("/count{id}"));
                    if status == Some(200) {
                        answered.fetch_add(1, Ordering::SeqCst);
                    }
                    asked.push((id, status));
                    std::thread::sleep(Duration::from_millis(5));
                }
                asked
            })
        };
        let asking = (0..4).map(client).collect();
        Self {
            stop,
            answered,
            asking,
        }
    }

    /// Waits until one more request is answered with 200: a machine can be through with a step of a test before
    /// the first client has asked.
    fn one_more_answer(&self) {
        let (had, began) = (self.answered.load(Ordering::SeqCst), Instant::now());
        while self.answered.load(Ordering::SeqCst) == had {
            assert!(began.elapsed() < HANG, "no answer after {had}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Stops them. No request may have arrived twice, and one that was answered has arrived.
    fn arrived_once(self, data: &Path) {
        // On a loaded machine the engines can come and go before one request got through: wait for the first.
        let began = Instant::now();
        while !data.join("arrived").exists() {
            assert!(began.elapsed() < HANG, "no request arrived");
            std::thread::sleep(Duration::from_millis(5));
        }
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
        let published = discovery_dir(data.0.to_str(), &data.0.join("home"));
        let discovery = discovery_path(&published, port);
        if Engine::Any.is_real() {
            let found = std::fs::read_to_string(&discovery).expect("for other programs");
            let found: serde_json::Value = serde_json::from_str(&found).expect("JSON");
            assert_eq!(found["port"], port, "the port that others can reach");
            assert_eq!(found["pid"], programs.engine().pid);
        }
        app.quit();
        programs.are_gone();
        is_tidy(&data.0, port);
        assert!(cfg!(windows) || !discovery.exists());
    }
}

/// What the engine writes is not what the front door says: its line with the front door's words leaves it up for the app.
#[test]
fn only_the_front_door_says_that_the_engine_is_down() {
    let (data, port) = (Folder::new(), free_port());
    let app = App::up(&data.0, port, Engine::Counting);
    assert_eq!(ask(port, "/say"), Some(200));
    let said = "[front-door] the TypeScript engine z";
    let began = Instant::now();
    while !app.sup.tail().contains(said) {
        assert!(began.elapsed() < HANG, "{}", app.sup.tail());
        std::thread::sleep(Duration::from_millis(5));
    }
    let own = app.sup.door();
    assert!(!own.engine_is_down(), "{own:?}");
    app.quit();
}

/// A request that the front door refuses and writes down: a body far over the limit.
fn refused(port: u16, method: &str, path: &str) {
    let mut stream =
        TcpStream::connect(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).expect("it listens");
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: 99999999999999\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).expect("sent");
    let _ = stream.read_to_end(&mut Vec::new());
}

/// Its word about the engine holds while requests that it refuses, and writes down, come in: one with a very long
/// first word, then many.
#[test]
fn refused_requests_do_not_bring_a_down_engine_up() {
    let (data, port) = (Folder::new(), free_port());
    let app = App::up(&data.0, port, Engine::Counting);
    // The front door starts the next engine after a pause that grows, so a later round has more time.
    for round in 0..6 {
        kill(app.programs().engine());
        let began = Instant::now();
        while !app.sup.door().engine_is_down() {
            assert!(began.elapsed() < HANG, "{}", app.sup.tail());
            std::thread::sleep(Duration::from_millis(5));
        }
        refused(port, &"A".repeat(9000), "/x");
        for _ in 0..40 {
            refused(port, "POST", &format!("/{}", "p".repeat(190)));
        }
        let last = format!("/last-{round}");
        refused(port, "POST", &last);
        while !app.sup.tail().contains(&last) {
            assert!(began.elapsed() < HANG, "{}", app.sup.tail());
            std::thread::sleep(Duration::from_millis(5));
        }
        let down = app.sup.door().engine_is_down();
        // Still down after the look: then it was down at the look.
        if ask(port, "/say") == Some(503) {
            assert!(down, "{:?}", app.sup.door());
            return app.quit();
        }
        while app.sup.door().engine_is_down() || ask(port, "/say") != Some(200) {
            assert!(began.elapsed() < HANG, "{}", app.sup.tail());
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    panic!("the engine was up again before the look in every round");
}

/// The front door starts the next one, and the app's window is told.
#[test]
fn a_crashed_engine_comes_back() {
    let (data, port) = (Folder::new(), free_port());
    let mut app = App::up(&data.0, port, Engine::Counting);
    let clients = Clients::start(port);
    for _ in 0..rounds() {
        let before = app.programs();
        assert!(!app.sup.door().engine_is_down());
        // The engine is killed while the clients ask, and the one that comes back answers them.
        clients.one_more_answer();
        kill(before.engine());
        let began = Instant::now();
        while !app.sup.door().engine_is_down() {
            assert!(began.elapsed() < HANG, "{}", app.sup.tail());
            std::thread::sleep(Duration::from_millis(5));
        }
        while app.sup.door().engine_is_down() {
            assert!(began.elapsed() < HANG, "{}", app.sup.tail());
            std::thread::sleep(Duration::from_millis(5));
        }
        app.wait();
        let after = app.programs();
        assert_eq!(after.door().pid, before.door().pid, "the same front door");
        assert_ne!(after.engine().pid, before.engine().pid);
        assert_eq!(app.sup.exit(), None);
        clients.one_more_answer();
    }
    clients.arrived_once(&data.0);
    let programs = app.programs();
    app.quit();
    programs.are_gone();
    is_tidy(&data.0, port);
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
        is_tidy(&data.0, port);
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
        let (mut app, door) = app_elsewhere(&data.0, port);
        let programs = Programs::under(door);
        app.kill().expect("it runs");
        app.wait().expect("it ends");
        longest = longest.max(programs.are_gone());
        // The next start, at once and on the same port.
        let next = App::up(&data.0, port, Engine::Any);
        let programs = next.programs();
        next.quit();
        programs.are_gone();
        is_tidy(&data.0, port);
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

/// How an app or one of its programs comes to its end.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Quit,
    EngineCrash,
    DoorCrash,
    AppKilled,
}

/// What an app has while it runs: its programs, its dictation server with the real engine, and its files.
#[derive(Debug, PartialEq)]
struct Own {
    door: u32,
    engine: u32,
    dictation: Option<u32>,
    files: Vec<(String, String)>,
}

impl Own {
    fn of(data: &Path, port: u16, door: u32) -> Self {
        let began = Instant::now();
        let real = Engine::Any.is_real() && cfg!(unix);
        let (programs, dictation) = loop {
            let programs = Programs::under(door);
            let dictation = programs.0.iter().find(|r| {
                let line = r.command.as_deref().unwrap_or_default();
                line.contains("ggml-tiny") && line.contains("--port") && r.ppid == programs.0[1].pid
            });
            let dictation = dictation.map(|r| r.pid);
            if dictation.is_some() || !real {
                break (programs, dictation);
            }
            assert!(began.elapsed() < HANG, "no dictation server: {programs:?}");
            std::thread::sleep(Duration::from_millis(50));
        };
        let port = port.to_string();
        let mut files = Vec::new();
        for entry in std::fs::read_dir(data).expect("a folder").flatten() {
            let name = entry.file_name().into_string().expect("UTF-8");
            if !name.contains(&port) {
                continue;
            }
            let content = if entry.path().is_dir() {
                let inside = std::fs::read_dir(entry.path()).expect("a folder").flatten();
                let names: Vec<_> = inside.map(|f| f.file_name()).collect();
                format!("{names:?}")
            } else {
                std::fs::read_to_string(entry.path()).expect("text")
            };
            files.push((name, content));
        }
        files.sort();
        // The socket folder and the note, and with the real engine two for other programs.
        assert_eq!(
            files.len(),
            if Engine::Any.is_real() { 4 } else { 2 },
            "{files:?}"
        );
        Self {
            door: programs.door().pid,
            engine: programs.engine().pid,
            dictation,
            files,
        }
    }
}

/// An app in a process of its own, which can be killed.
fn app_elsewhere(data: &Path, port: u16) -> (std::process::Child, u32) {
    let mut app = std::process::Command::new(std::env::current_exe().expect("a path"))
        .args([
            "--exact",
            "app_that_gets_killed",
            "--ignored",
            "--nocapture",
        ])
        .env("APP_DATA", data)
        .env("APP_PORT", port.to_string())
        .stdout(Stdio::piped())
        .spawn()
        .expect("it starts");
    let out = BufReader::new(app.stdout.take().expect("piped"));
    let door = out.lines().map_while(Result::ok).find_map(|line| {
        let pid = line.strip_prefix("up ")?;
        pid.parse().ok()
    });
    (app, door.expect("it comes up"))
}

/// Two apps on one data folder and two ports. Whichever of them ends, and however: nothing of the other one ends, starts
/// again or goes from the folder, and the one that ended comes back beside it.
#[test]
fn two_apps_on_one_data_folder_leave_each_other_alone() {
    use Way::{AppKilled, DoorCrash, EngineCrash, Quit};
    for round in 0..rounds() {
        for (way, first_leaves) in [Quit, EngineCrash, DoorCrash, AppKilled]
            .into_iter()
            .flat_map(|way| [(way, true), (way, false)])
        {
            let what = format!("{way:?}, first {first_leaves}");
            let (data, ports) = (Folder::new(), [free_port(), free_port()]);
            let data = &data.0;
            let start = |port| {
                if way == AppKilled {
                    Err(app_elsewhere(data, port))
                } else {
                    Ok(App::up(data, port, Engine::Any))
                }
            };
            let (stays, leaves) = if first_leaves {
                let leaves = start(ports[1]);
                // Its dictation server is there before the other one starts.
                let door = leaves.as_ref().map_or_else(|(_, door)| *door, App::door);
                Own::of(data, ports[1], door);
                (App::up(data, ports[0], Engine::Any), leaves)
            } else if round % 2 == 1 && way != AppKilled {
                // Both at once.
                let mut both = ports.map(|port| App::start(data, port, Engine::Any));
                both.iter_mut().for_each(App::wait);
                both.iter().for_each(App::start_dictation);
                let [stays, leaves] = both;
                (stays, Ok(leaves))
            } else {
                let stays = App::up(data, ports[0], Engine::Any);
                Own::of(data, ports[0], stays.door());
                (stays, start(ports[1]))
            };
            let mut stays = stays;
            let before = Own::of(data, ports[0], stays.door());
            let door = leaves.as_ref().map_or_else(|(_, door)| *door, App::door);
            let dictation = Own::of(data, ports[1], door).dictation;
            let programs = Programs::under(door);
            match leaves {
                Ok(app) if way == Quit => app.quit(),
                Ok(mut app) if way == EngineCrash => {
                    kill(programs.engine());
                    let began = Instant::now();
                    while !app.sup.door().engine_is_down() {
                        assert!(began.elapsed() < HANG, "{}", app.sup.tail());
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    app.wait();
                    // The next engine ends the dictation server of the one that crashed.
                    let left = programs.0.iter().filter(|r| Some(r.pid) == dictation);
                    Programs(left.cloned().collect()).are_gone();
                    app.quit();
                }
                Ok(mut app) => {
                    kill(programs.door());
                    let began = Instant::now();
                    while app.sup.exit().is_none() {
                        assert!(began.elapsed() < HANG, "its end is seen");
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
                Err((mut app, _)) => {
                    app.kill().expect("it runs");
                    app.wait().expect("it ends");
                }
            }
            Programs(vec![programs.door().clone(), programs.engine().clone()]).are_gone();
            assert_eq!(Own::of(data, ports[0], stays.door()), before, "{what}");
            assert_eq!(stays.sup.exit(), None, "{what}");
            assert!(ask(ports[0], "/").is_some(), "{what}");

            let again = App::up(data, ports[1], Engine::Any);
            assert_eq!(Own::of(data, ports[0], stays.door()), before, "{what}");
            stays.quit();
            is_tidy(data, ports[0]);
            assert!(ask(ports[1], "/").is_some(), "{what}");
            again.quit();
            is_tidy(data, ports[1]);
        }
    }
}

/// What the splash reads while the start waits, and what the user is told at the end of it.
#[test]
fn a_start_that_waits_says_so_at_once() {
    let (data, port) = (Folder::new(), free_port());
    let group = format!("front-door-{port}");
    let lock = lucid_base::common_lock::group_lock(&data.0, &group, Duration::ZERO);
    let lock = lock.expect("a lock").expect("it is free");
    let mut app = App::start(&data.0, port, Engine::Counting);
    let waits = || app.output.door().waiting().map(str::to_owned);
    let began = Instant::now();
    let why = loop {
        if let Some(why) = waits() {
            break why;
        }
        assert!(began.elapsed() < Duration::from_secs(30), "it says nothing");
        std::thread::sleep(Duration::from_millis(5));
    };
    println!("said after {:?}", began.elapsed());
    let named = format!("another LUCID on port {port} uses the data folder");
    assert!(why.contains(&named), "{why}");
    drop(lock);
    app.wait();
    assert_eq!(app.output.door().waiting(), None, "it goes on");
    app.quit();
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
